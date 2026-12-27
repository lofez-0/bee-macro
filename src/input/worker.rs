//! 입력 담당 프로세스. 표준 입력으로 명령을 받고 표준 출력으로 결과를 알린다.

use std::io::{BufRead, Write};
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};
use std::{hint, thread};

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetCursorPos, GetForegroundWindow, WindowFromPoint,
};

use super::engine::{Engine, Sensors};
use super::keys::SystemKeys;
use super::protocol::{Command, StopReason};

/// 이 시간 안에 키를 떼야 하면 잠들지 않고 기다린다.
const SPIN: Duration = Duration::from_millis(2);

fn read_sensors(stop_vk: i32, last_cursor: (i32, i32)) -> Sensors {
    let mut point = POINT::default();
    // SAFETY: 유효한 POINT를 넘기는 단순 조회다.
    unsafe {
        // 화면 잠금 등으로 실패하면 이전 값을 쓴다. 그때는 앞 창도 바뀌므로 어차피 멈춘다.
        let cursor =
            if GetCursorPos(&mut point).is_ok() { (point.x, point.y) } else { last_cursor };
        Sensors {
            foreground: GetForegroundWindow().0 as isize,
            under_cursor: GetAncestor(WindowFromPoint(point), GA_ROOT).0 as isize,
            cursor,
            stop_key: GetAsyncKeyState(stop_vk) as u16 & 0x8000 != 0,
        }
    }
}

pub fn run(stop_vk: i32, mouse_stop_px: i32) {
    let (command_tx, commands) = mpsc::channel();
    thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if command_tx.send(Command::parse(&line)).is_err() {
                break;
            }
        }
        // 본체가 사라지면 command_tx가 없어지고, 아래 반복문이 알아챈다.
    });

    // 본체가 결과를 읽지 않아도 키를 떼는 일이 막히지 않도록 쓰기를 따로 돌린다.
    let (event_tx, events) = mpsc::channel::<String>();
    let writer = thread::spawn(move || {
        let mut out = std::io::stdout().lock();
        for line in events {
            if writeln!(out, "{line}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    });

    let mut engine = Engine::new(SystemKeys, mouse_stop_px);
    let mut sensors = read_sensors(stop_vk, (0, 0));
    loop {
        sensors = read_sensors(stop_vk, sensors.cursor);
        let gone = loop {
            match commands.try_recv() {
                Ok(Some(command)) => {
                    // 앞 명령이 마우스를 옮겼을 수 있어 매번 새로 읽는다.
                    sensors = read_sensors(stop_vk, sensors.cursor);
                    engine.handle(command, Instant::now(), &sensors);
                }
                Ok(None) => engine.stop(StopReason::BadMessage),
                Err(TryRecvError::Empty) => break false,
                Err(TryRecvError::Disconnected) => break true,
            }
        };
        if gone {
            engine.stop(StopReason::ParentGone);
        } else {
            engine.tick(Instant::now(), &sensors);
        }
        for event in engine.take_events() {
            let _ = event_tx.send(event.encode());
        }
        if gone {
            break;
        }
        match engine.next_deadline().map(|d| d.saturating_duration_since(Instant::now())) {
            Some(left) if left <= SPIN => {
                let end = Instant::now() + left;
                while Instant::now() < end {
                    hint::spin_loop();
                }
            }
            _ => thread::sleep(Duration::from_millis(1)),
        }
    }
    drop(event_tx);
    let _ = writer.join();
}
