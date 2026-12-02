// 릴리스 빌드에서는 콘솔 창을 띄우지 않는다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod book;
mod csv_file;
mod edit;
mod files;
mod grid;
mod print;
mod touch;
mod ui;
mod view;
mod xlsx;

use std::path::{Path, PathBuf};

use gpui::{
    App, Bounds, Focusable, QuitMode, TitlebarOptions, Window, WindowBounds, WindowOptions,
    prelude::*, px, size,
};
use gpui_platform::application;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use book::Book;
use view::SheetView;

/// 통합 문서 창. `path`가 없으면 빈 문서다.
pub fn open_window(path: Option<PathBuf>, cx: &mut App) {
    // 열지 못하면 빈 문서에 이유를 보여 준다.
    let (book, error) = match path.map(|path| Book::open(&path)) {
        Some(Ok(book)) => (Ok(book), None),
        Some(Err(error)) => (Book::new(), Some(error)),
        None => (Book::new(), None),
    };
    let book = match book {
        Ok(book) => book,
        Err(error) => return eprintln!("문서를 만들 수 없습니다: {error}"),
    };
    let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("OneSheet".into()),
            // 제목 표시줄은 직접 그린다.
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        let view = cx.new(|cx| SheetView::new(book, error, cx));
        let closing = view.clone();
        window.on_window_should_close(cx, move |window, cx| {
            closing.update(cx, |view, cx| view.should_close(window, cx))
        });
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    if let Err(error) = opened {
        eprintln!("창을 열 수 없습니다: {error}");
    }
}

/// `--convert 입력 출력`: 창 없이 첫 시트를 기준으로 형식을 바꿔 저장한다.
fn convert(input: &Path, output: &Path) -> Result<(), String> {
    let mut book = Book::open(input)?;
    let sheet = book.sheets().first().map_or(0, |s| s.0);
    println!("{}", book.save(output, sheet)?);
    Ok(())
}

/// 인쇄 창의 부모로 쓸 Win32 창 핸들. 얻지 못하면 0.
pub fn window_handle(window: &Window) -> isize {
    match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
        _ => 0,
    }
}

/// `--print-to-pdf 입력 출력`: 창 없이 첫 시트를 PDF로 인쇄한다.
fn print_to_pdf(input: &Path, output: PathBuf) -> Result<(), String> {
    let book = Book::open(input)?;
    let index = book.sheets().first().map_or(0, |s| s.0);
    let sheet = print::page::Sheet::new(&book, index)?;
    let name = input
        .file_name()
        .map_or_else(|| "OneSheet".into(), |n| n.to_string_lossy().into_owned());
    futures::executor::block_on(print::save_pdf(name, sheet, output))
        .map_err(|_| "인쇄가 중단되었습니다".to_string())?
}

fn main() {
    let mut arguments = std::env::args_os().skip(1).map(PathBuf::from);
    let first = arguments.next();
    let mode = first.as_deref().and_then(Path::to_str);
    if let Some(mode @ ("--convert" | "--print-to-pdf")) = mode {
        let result = match (arguments.next(), arguments.next()) {
            (Some(input), Some(output)) => {
                let output = std::path::absolute(&output).unwrap_or(output);
                if mode == "--convert" {
                    convert(&input, &output)
                } else {
                    print_to_pdf(&input, output)
                }
            }
            _ => Err("사용법: onesheet --convert|--print-to-pdf 입력 출력".into()),
        };
        if let Err(error) = result {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            view::bind_keys(cx);
            // 명령줄로 받은 파일을 연다.
            open_window(first, cx);
            cx.activate(true);
        });
}
