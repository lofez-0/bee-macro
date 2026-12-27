//! 로블록스 게임 창 찾기.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClientRect, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::{BOOL, PWSTR};

/// 창 제목은 누구나 흉내 낼 수 있어 실행 파일 이름으로 찾는다. Studio는 걸리지 않는다.
const GAME_EXE: &str = "RobloxPlayerBeta.exe";

/// 가상 화면 좌표의 사각형.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Area {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn intersect(&self, other: &Area) -> Option<Area> {
        let area = Area {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (area.width() > 0 && area.height() > 0).then_some(area)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GameWindow {
    pub handle: isize,
    /// 테두리와 제목 줄을 뺀 게임 화면.
    pub client: Area,
    pub minimized: bool,
}

impl GameWindow {
    /// 클릭할 때 마우스를 둘 자리. 메뉴와 단축 칸이 없는 화면 가운데 조금 아래다.
    pub fn rest_point(&self) -> (i32, i32) {
        let c = &self.client;
        (c.left + c.width() / 2, c.top + c.height() * 3 / 5)
    }
}

/// 배율이 100%가 아닌 모니터에서도 실제 픽셀 좌표를 쓰게 한다. 창을 다루기 전에 한 번 부른다.
pub fn use_real_pixels() {
    // SAFETY: 인자가 상수인 단순 설정이다. 이미 설정돼 있으면 실패하지만 문제없다.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

pub fn foreground() -> isize {
    // SAFETY: 인자가 없는 조회다.
    unsafe { GetForegroundWindow().0 as isize }
}

/// 창을 앞으로 가져오고 실제로 앞에 왔는지 확인한다. 클릭이나 키는 보내지 않는다.
pub fn bring_to_front(handle: isize) -> bool {
    if foreground() == handle {
        return true;
    }
    let window = HWND(handle as *mut _);
    // SAFETY: 창 핸들이 이미 닫혔어도 각 함수가 실패할 뿐이다.
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        // Windows는 뒤에 있는 프로그램이 창을 바꾸는 것을 막는다. 지금 앞 창의 입력에 잠시
        // 연결하면 허용된다.
        let front = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let me = GetCurrentThreadId();
        let attached = front != 0 && front != me && AttachThreadInput(me, front, true).as_bool();
        let _ = SetForegroundWindow(window);
        if attached {
            let _ = AttachThreadInput(me, front, false);
        }
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline {
        if foreground() == handle {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

pub fn find_game() -> Vec<GameWindow> {
    let mut handles: Vec<HWND> = Vec::new();
    // SAFETY: 콜백은 EnumWindows가 끝나기 전에만 handles를 쓴다.
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&raw mut handles as isize));
    }
    handles.into_iter().filter_map(describe).collect()
}

unsafe extern "system" fn collect(window: HWND, param: LPARAM) -> BOOL {
    // SAFETY: find_game이 넘긴 Vec의 주소다.
    unsafe {
        if IsWindowVisible(window).as_bool() {
            (*(param.0 as *mut Vec<HWND>)).push(window);
        }
    }
    true.into()
}

fn describe(window: HWND) -> Option<GameWindow> {
    if !exe_name(window)?.eq_ignore_ascii_case(GAME_EXE) {
        return None;
    }
    let mut rect = RECT::default();
    let mut origin = POINT::default();
    // SAFETY: 유효한 창 핸들과 구조체로 조회만 한다.
    unsafe {
        GetClientRect(window, &mut rect).ok()?;
        if !ClientToScreen(window, &mut origin).as_bool() {
            return None;
        }
        Some(GameWindow {
            handle: window.0 as isize,
            client: Area {
                left: origin.x,
                top: origin.y,
                right: origin.x + rect.right,
                bottom: origin.y + rect.bottom,
            },
            minimized: IsIconic(window).as_bool(),
        })
    }
}

fn exe_name(window: HWND) -> Option<String> {
    let mut pid = 0;
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: 조회 권한만 열고 바로 닫는다. 게임 메모리는 읽지 않는다.
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(process);
        result.ok()?;
    }
    let path = String::from_utf16_lossy(&buffer[..length as usize]);
    path.rsplit('\\').next().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 겹치는_부분만_남긴다() {
        let screen = Area { left: 0, top: -1080, right: 1920, bottom: 0 };
        let window = Area { left: -100, top: -200, right: 700, bottom: 400 };
        let expected = Area { left: 0, top: -200, right: 700, bottom: 0 };
        assert_eq!(screen.intersect(&window), Some(expected));
        let below = Area { left: 0, top: 0, right: 10, bottom: 10 };
        assert_eq!(screen.intersect(&below), None);
    }
}
