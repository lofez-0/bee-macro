//! 실제 입력 담당 프로세스를 띄워 키가 남지 않는지 확인한다.
//!
//! 화면이 있는 PC에서 직접 돌린다: cargo test --test input_worker -- --ignored --test-threads=1
//! 왼쪽 Shift만 쓴다. 로블록스에서는 Shift Lock이 바뀔 수 있어, 로블록스가 앞에 있으면 돌지 않는다.
//! 도는 동안 마우스와 창을 건드리면 실패한다.

use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use bee_macro::input::InputClient;
use bee_macro::input::keys::Key;
use bee_macro::input::protocol::{Event, StopReason};
use bee_macro::window;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LSHIFT};

const F8: i32 = 0x77;

fn shift_down() -> bool {
    unsafe { GetAsyncKeyState(VK_LSHIFT.0 as i32) as u16 & 0x8000 != 0 }
}

fn wait_shift(down: bool, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if shift_down() == down {
            return true;
        }
        sleep(Duration::from_millis(1));
    }
    false
}

fn holding_shift() -> InputClient {
    window::use_real_pixels();
    let front = window::foreground();
    assert!(
        window::find_game().iter().all(|g| g.handle != front),
        "로블록스가 아닌 창을 앞에 두세요"
    );
    let mut input =
        InputClient::spawn(Path::new(env!("CARGO_BIN_EXE_bee-macro")), F8, 200).unwrap();
    input.arm(window::foreground()).unwrap();
    assert_eq!(input.wait_event(Duration::from_secs(3)), Some(Event::Armed));
    input.hold(&[Key::Shift], 5000).unwrap();
    assert!(wait_shift(true, Duration::from_millis(200)), "Shift가 눌리지 않았다");
    input
}

#[test]
#[ignore = "화면이 있는 PC에서만"]
fn 신호가_끊기면_키를_뗀다() {
    let input = holding_shift();
    assert!(wait_shift(false, Duration::from_millis(450)));
    let event = input.wait_event(Duration::from_secs(1));
    assert_eq!(event, Some(Event::Stopped(StopReason::HeartbeatLost)));
}

#[test]
#[ignore = "화면이 있는 PC에서만"]
fn 본체와_연결이_끊기면_바로_뗀다() {
    let input = holding_shift();
    let start = Instant::now();
    drop(input);
    assert!(wait_shift(false, Duration::from_millis(100)));
    assert!(start.elapsed() < Duration::from_millis(250), "{:?}", start.elapsed());
}

#[test]
#[ignore = "화면이 있는 PC에서만"]
fn 입력_담당이_죽으면_본체가_뗀다() {
    let mut input = holding_shift();
    let pid = input.worker_pid().to_string();
    let killed =
        std::process::Command::new("taskkill").args(["/F", "/PID", &pid]).output().unwrap();
    assert!(killed.status.success());
    let end = Instant::now() + Duration::from_secs(1);
    while input.ping().is_ok() && Instant::now() < end {
        sleep(Duration::from_millis(10));
    }
    assert!(wait_shift(false, Duration::from_millis(50)));
}

#[test]
#[ignore = "화면이 있는 PC에서만"]
fn 앞에_없는_창에는_키를_보내지_않는다() {
    let mut input =
        InputClient::spawn(Path::new(env!("CARGO_BIN_EXE_bee-macro")), F8, 200).unwrap();
    input.arm(1).unwrap();
    let id = input.hold(&[Key::Shift], 1000).unwrap();
    let limit = Duration::from_secs(3);
    assert_eq!(input.wait_event(limit), Some(Event::Stopped(StopReason::FocusLost)));
    assert_eq!(input.wait_event(limit), Some(Event::Rejected { id }));
    assert!(!shift_down());
}
