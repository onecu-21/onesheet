//! 인쇄. 화면에서는 미리보기가 있는 Windows 인쇄 창을 열고,
//! 명령줄에서는 "Microsoft Print to PDF"로 파일에 저장한다.

mod d2d;
mod dialog;
pub mod page;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use futures::channel::oneshot;
use gpui::{Context, Window};
use windows::{
    Win32::{
        Graphics::{Direct2D::Common::D2D_SIZE_F, Dxgi::IDXGISurface},
        Storage::Xps::Printing::{
            IPrintDocumentPackageTarget, IPrintDocumentPackageTargetFactory,
            PrintDocumentPackageTargetFactory,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            STGM_CREATE, STGM_SHARE_DENY_NONE, STGM_WRITE,
        },
        UI::Shell::SHCreateStreamOnFileEx,
    },
    core::HSTRING,
};
use windows_numerics::Matrix3x2;

use d2d::{Canvas, Devices};
use page::{Page, Sheet};

const PDF_PRINTER: &str = "Microsoft Print to PDF";
/// 파일로 인쇄할 때의 용지 (A4).
const A4: (f32, f32) = (793.7, 1122.5);

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Printed,
    Cancelled,
}

/// 인쇄할 시트. 여러 스레드에서 쪽을 나누고 그릴 수 있다.
pub struct Job {
    sheet: Sheet,
}

fn text(error: windows::core::Error) -> String {
    error.message()
}

impl Job {
    /// 표가 넓으면 가로 방향.
    fn landscape(&self) -> bool {
        self.sheet.is_wide(A4.0)
    }

    fn pages(&self, paper: (f32, f32)) -> Result<Vec<Page>, String> {
        self.sheet.pages(paper)
    }

    /// 현재 대상에 쪽 하나를 그린다. `zoom`은 미리보기 배율.
    fn paint(&self, canvas: &mut Canvas, page: &Page, zoom: f32) -> Result<(), String> {
        // SAFETY: BeginDraw 뒤에 호출된다.
        unsafe {
            canvas.context.SetTransform(&Matrix3x2 {
                M11: zoom,
                M12: 0.,
                M21: 0.,
                M22: zoom,
                M31: 0.,
                M32: 0.,
            });
        }
        page.ops
            .iter()
            .try_for_each(|op| canvas.draw(op))
            .map_err(text)
    }

    /// 미리보기 한 장. `area`는 표면의 크기(DIP).
    fn preview(
        &self,
        devices: &Devices,
        page: &Page,
        zoom: f32,
        area: (f32, f32),
        dpi: f32,
    ) -> Result<IDXGISurface, String> {
        let context = devices.context().map_err(text)?;
        let pixel = |length: f32| (length * dpi / 96.).ceil().clamp(1., 8192.) as u32;
        let (surface, target) = devices
            .surface(&context, pixel(area.0), pixel(area.1), dpi)
            .map_err(text)?;
        let mut canvas = Canvas::new(devices, &context);
        // SAFETY: 대상 설정, 그리기, 끝내기를 순서대로 한다.
        unsafe {
            context.SetTarget(&target);
            context.SetDpi(dpi, dpi);
            context.BeginDraw();
            context.Clear(Some(&d2d::color(0xffffff)));
        }
        let drawn = self.paint(&mut canvas, page, zoom);
        // SAFETY: 위의 BeginDraw를 끝낸다.
        unsafe {
            context.EndDraw(None, None).map_err(text)?;
            context.SetTarget(None);
        }
        drawn.map(|()| surface)
    }

    /// 고른 쪽들을 인쇄 대상에 보낸다.
    fn send(
        &self,
        devices: &Devices,
        target: &IPrintDocumentPackageTarget,
        pages: &[Page],
        chosen: &[usize],
    ) -> Result<(), String> {
        // SAFETY: 장치와 대상은 유효하다.
        let control = unsafe {
            devices
                .d2d
                .CreatePrintControl(&devices.imaging, target, None)
        }
        .map_err(text)?;
        let added = chosen
            .iter()
            .filter_map(|&index| pages.get(index))
            .try_for_each(|page| {
                let context = devices.context().map_err(text)?;
                let mut canvas = Canvas::new(devices, &context);
                // SAFETY: 명령 목록에 한 쪽을 기록한다.
                let list = unsafe {
                    let list = context.CreateCommandList().map_err(text)?;
                    context.SetTarget(&list);
                    context.BeginDraw();
                    list
                };
                let drawn = self.paint(&mut canvas, page, 1.);
                // SAFETY: 기록을 끝내고 인쇄 작업에 넣는다.
                unsafe {
                    context.EndDraw(None, None).map_err(text)?;
                    drawn?;
                    list.Close().map_err(text)?;
                    control
                        .AddPage(
                            &list,
                            D2D_SIZE_F {
                                width: page.width,
                                height: page.height,
                            },
                            None,
                            None,
                            None,
                        )
                        .map_err(text)
                }
            });
        // 실패해도 작업은 닫아야 한다.
        // SAFETY: 위에서 만든 인쇄 제어 객체다.
        let closed = unsafe { control.Close() }.map_err(text);
        added.and(closed)
    }

    /// "Microsoft Print to PDF"로 파일에 저장하고, 다 쓰일 때까지 기다린다.
    fn save(&self, name: &str, path: &Path) -> Result<(), String> {
        let pages = self.pages(if self.landscape() { (A4.1, A4.0) } else { A4 })?;
        let _ = std::fs::remove_file(path);
        let devices = Devices::new().map_err(text)?;
        // 스트림 참조는 이 블록에서 모두 놓는다. 그래야 인쇄가 끝날 때 파일이 닫힌다.
        // SAFETY: 문자열은 호출 동안 유효하다.
        unsafe {
            let stream = SHCreateStreamOnFileEx(
                &HSTRING::from(path),
                (STGM_CREATE | STGM_WRITE | STGM_SHARE_DENY_NONE).0,
                0,
                true,
                None,
            )
            .map_err(text)?;
            let factory: IPrintDocumentPackageTargetFactory = CoCreateInstance(
                &PrintDocumentPackageTargetFactory,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(text)?;
            let target = factory
                .CreateDocumentPackageTargetForPrintJob(
                    &HSTRING::from(PDF_PRINTER),
                    &HSTRING::from(name),
                    &stream,
                    None,
                )
                .map_err(text)?;
            let all: Vec<usize> = (0..pages.len()).collect();
            self.send(&devices, &target, &pages, &all)?;
        }
        // 스풀러가 비동기로 쓰므로 PDF의 끝 표시가 나타날 때까지 기다린다.
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(120) {
            thread::sleep(Duration::from_millis(250));
            if let Ok(bytes) = std::fs::read(path)
                && bytes.trim_ascii_end().ends_with(b"%%EOF")
            {
                return Ok(());
            }
        }
        Err("PDF 저장이 끝나지 않았습니다".into())
    }
}

/// 파일로 인쇄하는 스레드를 시작한다.
pub fn save_pdf(
    name: String,
    sheet: Sheet,
    path: PathBuf,
) -> oneshot::Receiver<Result<(), String>> {
    let (sender, receiver) = oneshot::channel();
    thread::spawn(move || {
        // SAFETY: 새 스레드에서 한 번 COM을 초기화한다.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let _ = sender.send(Job { sheet }.save(&name, &path));
    });
    receiver
}

/// 미리보기가 있는 인쇄 창을 열고, 안내할 말을 `report`로 알려 준다.
pub fn open_dialog<V: 'static>(
    name: String,
    sheet: Sheet,
    window: &mut Window,
    cx: &mut Context<V>,
    report: fn(&mut V, Option<String>, &mut Context<V>),
) {
    let owner = crate::window_handle(window);
    // 창을 여는 호출은 화면 상태를 빌리지 않은 비동기 작업에서 한다.
    cx.spawn(async move |this, cx| {
        let opened = async {
            let job = Arc::new(Job { sheet });
            let (shown, done) = dialog::show(owner, name, job).map_err(text)?;
            if !shown.await.map_err(text)? {
                return Err("인쇄 창을 열 수 없습니다".to_string());
            }
            Ok(done)
        }
        .await;
        let message = match opened {
            Ok(done) => match done.await {
                Ok(Ok(Outcome::Printed)) => Some("인쇄를 보냈습니다".into()),
                // 창을 닫았거나 새 인쇄 요청이 이전 것을 대신한 경우.
                Ok(Ok(Outcome::Cancelled)) | Err(_) => None,
                Ok(Err(error)) => Some(format!("인쇄하지 못했습니다: {error}")),
            },
            Err(error) => Some(format!("인쇄하지 못했습니다: {error}")),
        };
        this.update(cx, |this, cx| report(this, message, cx)).ok();
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::Book;

    /// 인쇄 창이 미리보기를 요청할 때와 같은 경로로 표면에 그린다.
    #[test]
    fn draws_a_preview_surface() {
        // SAFETY: 시험 스레드에서 COM을 초기화한다.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut book = Book::new().unwrap();
        book.set(0, 1, 1, "미리보기").unwrap();
        book.set(0, 2, 1, "123456789012345").unwrap();
        let job = Job {
            sheet: Sheet::new(&book, 0).unwrap(),
        };
        let pages = job.pages((816., 1056.)).unwrap();
        let devices = Devices::new().unwrap();
        let surface = job
            .preview(&devices, &pages[0], 0.5, (408., 528.), 144.)
            .unwrap();
        // SAFETY: 방금 만든 표면의 설명을 읽는다.
        let description = unsafe { surface.GetDesc() }.unwrap();
        assert_eq!((description.Width, description.Height), (612, 792));
    }
}
