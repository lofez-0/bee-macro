//! 게임 위에 지금 상태, 인식한 것, 갈 경로를 보여 주는 창.
//!
//! 클릭은 게임으로 통과시키고 포커스도 가져가지 않는다. 기본으로는 화면 캡처에서도 빠져서,
//! 매크로가 자기 표시를 게임 화면으로 잘못 읽지 않는다.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::Context;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::vision::Region;
use crate::window::Area;

/// 이 색은 투명하게 비친다.
const CLEAR: COLORREF = rgb(1, 2, 3);
const BACKGROUND: COLORREF = rgb(18, 22, 28);
const TEXT: COLORREF = rgb(235, 238, 242);
const DIM: COLORREF = rgb(150, 158, 168);
const GOOD: COLORREF = rgb(80, 220, 130);
const WARN: COLORREF = rgb(255, 190, 70);
const LINE: COLORREF = rgb(70, 78, 88);
const DONE: COLORREF = rgb(90, 130, 200);

const PANEL: (i32, i32) = (340, 456);
const HUD: (i32, i32) = (1100, 130);
const REFRESH: Duration = Duration::from_millis(100);

const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    COLORREF(r | g << 8 | b << 16)
}

/// 게임 화면 위에 그릴 인식 표시. 좌표는 화면 가운데 위 기준.
#[derive(Clone, Debug)]
pub struct Mark {
    pub region: Region,
    pub label: String,
    pub good: bool,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub game: Option<Area>,
    pub state: String,
    pub running: bool,
    pub reason: String,
    pub bag: Option<f32>,
    pub hive: String,
    pub pollen: String,
    pub speed: String,
    pub marks: Vec<Mark>,
    pub next: Vec<String>,
    pub path_name: String,
    pub path: Vec<(f32, f32)>,
    /// 경로에서 끝낸 점의 번호와 지금 위치.
    pub path_done: usize,
    pub position: Option<(f32, f32)>,
    pub footer: String,
}

pub struct Overlay {
    view: Arc<Mutex<View>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Overlay {
    pub fn start(show_in_capture: bool) -> Self {
        let view = Arc::new(Mutex::new(View::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, quit) = (view.clone(), stop.clone());
        // 표시가 실패해도 매크로는 계속 돌아야 하므로 알리기만 한다.
        let thread = thread::spawn(move || {
            if let Err(e) = run(&shared, &quit, show_in_capture) {
                eprintln!("상태 표시 화면을 띄우지 못했습니다: {e:#}");
            }
        });
        Self { view, stop, thread: Some(thread) }
    }

    pub fn update(&self, change: impl FnOnce(&mut View)) {
        change(&mut self.view.lock().unwrap());
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(view: &Mutex<View>, stop: &AtomicBool, show_in_capture: bool) -> anyhow::Result<()> {
    // SAFETY: 이 스레드에서 만든 창과 그리기 자원을 같은 스레드에서만 쓰고 지운다.
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            lpszClassName: w!("bee-macro-overlay"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let panel = Canvas::new(PANEL, show_in_capture)?;
        let hud = Canvas::new(HUD, show_in_capture)?;
        while !stop.load(Ordering::Relaxed) {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
            let now = view.lock().unwrap().clone();
            if let Some(game) = now.game {
                // 오른쪽 아래는 게임 알림이 쌓이는 곳이라 그 위에 둔다.
                let x = game.right - PANEL.0 - 16;
                let y = (game.top + (game.height() - PANEL.1) * 2 / 5).max(game.top);
                panel.show(x, y, |c| draw_panel(c, &now));
                hud.show(game.left + game.width() / 2 - HUD.0 / 2, game.top, |c| draw_hud(c, &now));
            }
            thread::sleep(REFRESH);
        }
    }
    Ok(())
}

unsafe extern "system" fn window_proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: 받은 값을 그대로 넘긴다.
    unsafe { DefWindowProcW(w, m, wp, lp) }
}

/// 투명한 창 하나와 깜빡임을 막는 뒷면 그림.
struct Canvas {
    window: HWND,
    memory: HDC,
    bitmap: HBITMAP,
    font: HFONT,
    bold: HFONT,
    size: (i32, i32),
}

impl Canvas {
    unsafe fn new(size: (i32, i32), show_in_capture: bool) -> anyhow::Result<Self> {
        unsafe {
            let window = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW,
                w!("bee-macro-overlay"),
                w!("bee-macro"),
                WS_POPUP,
                0,
                0,
                size.0,
                size.1,
                None,
                None,
                None,
                None,
            )
            .context("창 만들기")?;
            SetLayeredWindowAttributes(window, CLEAR, 232, LWA_COLORKEY | LWA_ALPHA)?;
            if !show_in_capture {
                SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE)
                    .context("화면 캡처에서 빼기 (Windows 10 2004 이상 필요)")?;
            }
            let screen = GetDC(Some(window));
            let memory = CreateCompatibleDC(Some(screen));
            let bitmap = CreateCompatibleBitmap(screen, size.0, size.1);
            ReleaseDC(Some(window), screen);
            SelectObject(memory, bitmap.into());
            SetBkMode(memory, TRANSPARENT);
            Ok(Self { window, memory, bitmap, font: font(17, 400), bold: font(21, 700), size })
        }
    }

    unsafe fn show(&self, x: i32, y: i32, draw: impl FnOnce(&Canvas)) {
        unsafe {
            self.fill(0, 0, self.size.0, self.size.1, CLEAR);
            draw(self);
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOSIZE;
            let _ = SetWindowPos(self.window, Some(HWND_TOPMOST), x, y, 0, 0, flags);
            let screen = GetDC(Some(self.window));
            let _ =
                BitBlt(screen, 0, 0, self.size.0, self.size.1, Some(self.memory), 0, 0, SRCCOPY);
            ReleaseDC(Some(self.window), screen);
        }
    }

    unsafe fn fill(&self, x: i32, y: i32, w: i32, h: i32, color: COLORREF) {
        unsafe {
            let brush = CreateSolidBrush(color);
            FillRect(self.memory, &RECT { left: x, top: y, right: x + w, bottom: y + h }, brush);
            let _ = DeleteObject(brush.into());
        }
    }

    /// 폭을 넘는 글은 끝을 줄인다.
    unsafe fn text(&self, x: i32, y: i32, width: i32, text: &str, color: COLORREF, bold: bool) {
        // 빈 글을 넘기면 DrawTextW가 잘못된 주소를 읽어 프로그램이 죽는다.
        if text.is_empty() {
            return;
        }
        unsafe {
            SelectObject(self.memory, if bold { self.bold } else { self.font }.into());
            SetTextColor(self.memory, color);
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            let mut rect = RECT { left: x, top: y, right: x + width, bottom: y + 26 };
            let format = DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX;
            DrawTextW(self.memory, &mut wide, &mut rect, format);
        }
    }

    unsafe fn lines(&self, points: &[POINT], width: i32, color: COLORREF) {
        if points.len() < 2 {
            return;
        }
        unsafe {
            let pen = CreatePen(PS_SOLID, width, color);
            let old = SelectObject(self.memory, pen.into());
            let _ = Polyline(self.memory, points);
            SelectObject(self.memory, old);
            let _ = DeleteObject(pen.into());
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: new에서 만든 자원을 한 번씩 지운다.
        unsafe {
            let _ = DeleteDC(self.memory);
            for object in [self.bitmap.into(), self.font.into(), self.bold.into()] {
                let object: HGDIOBJ = object;
                let _ = DeleteObject(object);
            }
            let _ = DestroyWindow(self.window);
        }
    }
}

unsafe fn font(height: i32, weight: i32) -> HFONT {
    let mut font = LOGFONTW { lfHeight: -height, lfWeight: weight, ..Default::default() };
    font.lfCharSet = DEFAULT_CHARSET;
    font.lfQuality = ANTIALIASED_QUALITY;
    for (to, from) in font.lfFaceName.iter_mut().zip("맑은 고딕".encode_utf16()) {
        *to = from;
    }
    unsafe { CreateFontIndirectW(&font) }
}

unsafe fn draw_panel(c: &Canvas, view: &View) {
    let (width, height) = PANEL;
    let inner = width - 28;
    unsafe {
        c.fill(0, 0, width, height, BACKGROUND);
        let accent = if view.running { GOOD } else { WARN };
        c.fill(0, 0, 5, height, accent);
        c.text(16, 10, inner, &view.state, accent, true);
        c.text(16, 40, inner, &view.reason, TEXT, false);

        c.fill(16, 72, inner, 1, LINE);
        c.text(16, 80, inner, "인식한 것", DIM, false);
        match view.bag {
            Some(bag) => {
                c.text(16, 104, 120, &format!("가방 {:.0}%", bag * 100.0), TEXT, false);
                c.fill(120, 110, 200, 12, LINE);
                c.fill(120, 110, (200.0 * bag) as i32, 12, GOOD);
            }
            None => c.text(16, 104, inner, "가방: 보이지 않음", WARN, false),
        }
        c.text(16, 128, 150, &format!("벌집: {}", view.hive), TEXT, false);
        c.text(166, 128, inner - 150, &view.pollen, TEXT, false);
        c.text(16, 152, inner, &view.speed, DIM, false);

        c.fill(16, 184, inner, 1, LINE);
        c.text(16, 192, inner, "다음 동작", DIM, false);
        c.text(16, 216, inner, &view.next.join("  ·  "), TEXT, false);

        c.fill(16, 248, inner, 1, LINE);
        c.text(16, 256, inner, &format!("경로: {}", view.path_name), DIM, false);
        draw_path(c, view, (24, 288, inner - 16, 122));
        c.text(16, height - 32, inner, &view.footer, DIM, false);
    }
}

unsafe fn draw_path(c: &Canvas, view: &View, (x, y, width, height): (i32, i32, i32, i32)) {
    let place = fit(&view.path, view.position, (x, y, width, height));
    let points: Vec<POINT> = view.path.iter().map(|&p| place(p)).collect();
    let done = view.path_done.min(points.len());
    unsafe {
        if points.len() >= 2 {
            c.lines(&points, 2, DIM);
            c.lines(&points[..done], 3, DONE);
            let (start, end) = (points[0], points[points.len() - 1]);
            c.fill(end.x - 4, end.y - 4, 9, 9, WARN);
            c.fill(start.x - 3, start.y - 3, 7, 7, DONE);
        }
        if let Some(at) = view.position.map(&place) {
            c.fill(at.x - 5, at.y - 5, 11, 11, GOOD);
        }
    }
}

/// 경로를 가로세로 비율을 지키며 상자 안에 맞춘다. 앞쪽(y+)이 위로 간다.
fn fit(
    path: &[(f32, f32)],
    position: Option<(f32, f32)>,
    (x, y, width, height): (i32, i32, i32, i32),
) -> impl Fn((f32, f32)) -> POINT + use<> {
    let all = || path.iter().copied().chain(position);
    let range = |pick: fn((f32, f32)) -> f32| {
        let low = all().map(pick).fold(f32::INFINITY, f32::min);
        let high = all().map(pick).fold(f32::NEG_INFINITY, f32::max);
        if low <= high { (low, high) } else { (0.0, 0.0) }
    };
    let (left, right) = range(|p| p.0);
    let (bottom, top) = range(|p| p.1);
    let scale =
        (width as f32 / (right - left).max(0.1)).min(height as f32 / (top - bottom).max(0.1));
    let middle = ((left + right) / 2.0, (bottom + top) / 2.0);
    move |p| POINT {
        x: x + width / 2 + ((p.0 - middle.0) * scale) as i32,
        y: y + height / 2 - ((p.1 - middle.1) * scale) as i32,
    }
}

unsafe fn draw_hud(c: &Canvas, view: &View) {
    // 이 창의 가운데 위가 게임 화면의 가운데 위와 같다.
    let middle = HUD.0 / 2;
    for mark in &view.marks {
        let color = if mark.good { GOOD } else { WARN };
        let r = mark.region;
        let (x0, y0, x1, y1) = (r.x0 + middle, r.y0, r.x1 + middle, r.y1);
        let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)];
        unsafe {
            c.lines(&corners.map(|(x, y)| POINT { x, y }), 2, color);
            // 다른 인식 영역을 가리지 않도록 오른쪽 옆에 적는다.
            let width = 16 * mark.label.chars().count() as i32 + 8;
            c.fill(x1 + 3, y0, width, 26, BACKGROUND);
            c.text(x1 + 9, y0 + 1, width - 8, &mark.label, color, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 창은 만들지만 화면에 띄우지는 않고 그려 본다.
    #[test]
    fn 내용이_비어도_그릴_수_있다() {
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                lpszClassName: w!("bee-macro-overlay"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let canvas = Canvas::new(PANEL, true).unwrap();
            draw_panel(&canvas, &View::default());
            for done in 0..4 {
                let path = vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)];
                draw_panel(&canvas, &View { path, path_done: done, ..Default::default() });
            }
            let label = String::new();
            let marks = vec![Mark { region: crate::vision::BAG_BOX, label, good: true }];
            draw_hud(&canvas, &View { marks, ..Default::default() });
        }
    }

    #[test]
    fn 경로를_상자_안에_맞춘다() {
        let path = [(0.0, 0.0), (0.0, 3.0), (6.0, 3.0)];
        let place = fit(&path, None, (10, 20, 120, 100));
        // 가로 6칸이 폭 120에 맞으므로 한 칸이 20픽셀이다.
        assert_eq!(place((0.0, 0.0)), POINT { x: 10, y: 100 });
        assert_eq!(place((6.0, 3.0)), POINT { x: 130, y: 40 });
    }

    #[test]
    fn 빈_경로와_한_점도_그릴_수_있다() {
        assert_eq!(fit(&[], None, (0, 0, 100, 100))((0.0, 0.0)), POINT { x: 50, y: 50 });
        let at = fit(&[(5.0, 5.0)], Some((5.0, 5.0)), (0, 0, 100, 100))((5.0, 5.0));
        assert_eq!(at, POINT { x: 50, y: 50 });
    }
}
