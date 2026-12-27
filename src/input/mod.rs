//! 본체 쪽에서 입력 담당 프로세스를 띄우고 명령을 보낸다.

pub mod engine;
pub mod keys;
pub mod protocol;
pub mod worker;

use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

use keys::{Key, release_every_key};
use protocol::{Command, Event};

/// 본체 실행 파일을 입력 담당으로 띄울 때 쓰는 첫 번째 인자.
pub const WORKER_ARG: &str = "--input-worker";

/// 콘솔을 나누지 않으면 Ctrl+C가 입력 담당까지 함께 죽여 키가 눌린 채 남을 수 있다.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn is_vk_down(vk: i32) -> bool {
    // SAFETY: 숫자만 넘기는 조회다.
    unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 }
}

pub struct InputClient {
    child: Child,
    stdin: Option<ChildStdin>,
    events: Receiver<Event>,
    next_id: u64,
}

impl InputClient {
    pub fn spawn(exe: &Path, stop_vk: i32, mouse_stop_px: i32) -> io::Result<Self> {
        let mut child = std::process::Command::new(exe)
            .args([WORKER_ARG, &stop_vk.to_string(), &mouse_stop_px.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout을 파이프로 열었다");
        let (tx, events) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(event) = Event::parse(&line)
                    && tx.send(event).is_err()
                {
                    break;
                }
            }
        });
        Ok(Self { child, stdin, events, next_id: 1 })
    }

    /// 살아 있다는 신호. 별도 스레드가 아니라 판단 반복문에서 불러야 멈춤을 감지할 수 있다.
    pub fn ping(&mut self) -> io::Result<()> {
        self.send(Command::Ping)
    }

    pub fn arm(&mut self, window: isize) -> io::Result<()> {
        self.send(Command::Arm { window })
    }

    pub fn aim(&mut self, x: i32, y: i32) -> io::Result<()> {
        self.send(Command::Aim { x, y })
    }

    pub fn disarm(&mut self) -> io::Result<()> {
        self.send(Command::Disarm)
    }

    /// 키를 정해진 시간 동안 누른다. 끝나면 같은 번호의 Done이 온다.
    pub fn hold(&mut self, keys: &[Key], ms: u64) -> io::Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(Command::Hold { id, keys: keys.to_vec(), ms })?;
        Ok(id)
    }

    pub fn wait_event(&self, timeout: Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }

    pub fn worker_pid(&self) -> u32 {
        self.child.id()
    }

    fn send(&mut self, command: Command) -> io::Result<()> {
        let result = match &mut self.stdin {
            Some(stdin) => writeln!(stdin, "{}", command.encode()).and_then(|_| stdin.flush()),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        };
        if result.is_err() {
            // 입력 담당이 죽었다면 키를 떼 줄 곳이 본체뿐이다.
            self.stdin = None;
            release_every_key();
        }
        result
    }
}

impl Drop for InputClient {
    fn drop(&mut self) {
        self.stdin = None;
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            match self.child.try_wait() {
                Ok(Some(status)) if status.success() => return,
                Ok(None) => thread::sleep(Duration::from_millis(5)),
                _ => break,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        release_every_key();
    }
}
