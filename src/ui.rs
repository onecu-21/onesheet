//! 색과 UI 부품. 테두리와 장식을 줄인 단색 디자인 (onedocs와 같은 모양).

use gpui::{Div, SharedString, Stateful, Window, WindowControlArea, div, prelude::*, px, rgb};

/// 머리글 바탕.
pub const CANVAS: u32 = 0xf4f4f5;
pub const SURFACE: u32 = 0xffffff;
/// 얇은 구분선과 눈금선.
pub const LINE: u32 = 0xe4e4e7;
pub const TEXT: u32 = 0x27272a;
pub const MUTED: u32 = 0x8e8e96;
/// 강조 단추와 커서.
pub const ACCENT: u32 = 0x18181b;
const HOVER: u32 = 0xf4f4f5;
pub const ACTIVE: u32 = 0xe9e9ec;

/// 로고의 초록색. 선택한 칸의 테두리에도 쓴다.
pub const BRAND: u32 = 0x16a34a;
/// 창을 닫는 단추에 마우스를 올렸을 때의 색.
const CLOSE_HOVER: u32 = 0xe81123;

/// 로고: 모서리가 둥근 초록 네모에 흰 표(머리글 줄과 칸). 앱 아이콘(`assets/onesheet.ico`)과 같다.
fn logo() -> Div {
    let bar = |x: f32, y: f32, w: f32, h: f32| {
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .bg(rgb(SURFACE))
    };
    div()
        .relative()
        .flex_none()
        .size(px(22.))
        .rounded(px(5.))
        .bg(rgb(BRAND))
        // 머리글 줄
        .child(bar(4.5, 4.5, 13., 4.))
        // 가로줄
        .child(bar(4.5, 12., 13., 1.5))
        .child(bar(4.5, 16., 13., 1.5))
        // 세로줄
        .child(bar(4.5, 8., 1.5, 9.5))
        .child(bar(10.25, 8., 1.5, 9.5))
        .child(bar(16., 8., 1.5, 9.5))
}

/// 최소화, 최대화, 닫기 단추. 누르면 Windows가 처리한다.
fn window_control(id: &'static str, glyph: &'static str, area: WindowControlArea) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(46.))
        .h_full()
        .occlude()
        .window_control_area(area)
        .font_family("Segoe Fluent Icons")
        .text_size(px(10.))
        .hover(move |s| {
            if area == WindowControlArea::Close {
                s.bg(rgb(CLOSE_HOVER)).text_color(rgb(SURFACE))
            } else {
                s.bg(rgb(ACTIVE))
            }
        })
        .child(glyph)
}

/// Windows 제목 표시줄을 대신하는 상단 바: 로고, 파일 동작, 문서 이름, 창 단추.
/// 빈 곳을 끌면 창이 움직인다.
pub fn title_bar(window: &Window, name: String, actions: Vec<Stateful<Div>>) -> Div {
    let maximize = if window.is_maximized() {
        "\u{e923}"
    } else {
        "\u{e922}"
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(if crate::touch::active() { 52. } else { 40. }))
        .bg(rgb(SURFACE))
        .border_b_1()
        .border_color(rgb(LINE))
        .text_sm()
        .window_control_area(WindowControlArea::Drag)
        .child(div().flex().flex_none().pl_3().pr_2().child(logo()))
        .child(
            div()
                .flex()
                .flex_none()
                .gap_0p5()
                // 끌기 영역보다 위에 있어야 클릭을 받는다.
                .occlude()
                .children(actions),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px_3()
                .truncate()
                .text_center()
                .text_color(rgb(MUTED))
                .child(name),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .h_full()
                .child(window_control(
                    "minimize",
                    "\u{e921}",
                    WindowControlArea::Min,
                ))
                .child(window_control("maximize", maximize, WindowControlArea::Max))
                .child(window_control(
                    "close",
                    "\u{e8bb}",
                    WindowControlArea::Close,
                )),
        )
}

/// 위쪽의 도구 모음. 창이 좁으면 가로로 스크롤한다.
pub fn ribbon() -> Stateful<Div> {
    div()
        .id("ribbon")
        .flex()
        .flex_none()
        .overflow_x_scroll()
        .h(px(88.))
        .px_1()
        .bg(rgb(SURFACE))
        .border_b_1()
        .border_color(rgb(LINE))
        .text_sm()
}

/// 도구 모음의 한 줄.
pub fn row() -> Div {
    div().flex().items_center().gap_0p5().h(px(30.))
}

/// 두 줄의 도구와 아래의 이름으로 이루어진 묶음.
pub fn group(name: &'static str, first: Div, second: Div) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .justify_center()
        .px_2()
        .border_r_1()
        .border_color(rgb(LINE))
        .child(first)
        .child(second)
        .child(
            div()
                .flex()
                .justify_center()
                .text_size(px(10.))
                .text_color(rgb(MUTED))
                .child(name),
        )
}

/// 화면 아래의 상태 표시줄.
pub fn status_bar() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(crate::touch::target()))
        .px_2()
        .gap_0p5()
        .bg(rgb(SURFACE))
        .border_t_1()
        .border_color(rgb(LINE))
        .text_xs()
}

/// 테두리 없는 단추.
pub fn button(id: &'static str, label: impl IntoElement) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(crate::touch::target()))
        .min_w(px(crate::touch::target()))
        .px_2()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(rgb(HOVER)))
        .child(label)
}

/// 남는 공간을 차지하며 안내를 오른쪽에 보여 준다.
pub fn status(message: Option<SharedString>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .px_3()
        .truncate()
        .text_right()
        .text_color(rgb(MUTED))
        .children(message)
}

/// 터치 키보드를 보이거나 숨기는 단추. 마지막 입력이 터치일 때만 보여 준다.
pub fn keyboard_button() -> Stateful<Div> {
    button("keyboard", "키보드").on_click(|_, _, _| {
        if let Err(error) = crate::touch::toggle_keyboard() {
            eprintln!("{error}");
        }
    })
}
