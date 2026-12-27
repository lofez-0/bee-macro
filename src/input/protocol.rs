//! 본체와 입력 담당이 주고받는 한 줄짜리 메시지.

use super::keys::Key;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// 본체가 살아 있다는 신호.
    Ping,
    /// 이 창이 앞에 있는 동안만 키 입력을 허용한다.
    Arm {
        window: isize,
    },
    Hold {
        id: u64,
        keys: Vec<Key>,
        ms: u64,
    },
    /// 게임 창 안의 화면 좌표로 마우스를 옮긴다.
    Aim {
        x: i32,
        y: i32,
    },
    /// 누른 키를 모두 떼고 다시 Arm을 받을 때까지 입력을 막는다.
    Disarm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    StopKey,
    MouseMoved,
    FocusLost,
    HeartbeatLost,
    ParentGone,
    SendFailed,
    BadMessage,
    Requested,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Armed,
    Done { id: u64 },
    Rejected { id: u64 },
    Stopped(StopReason),
}

impl StopReason {
    const NAMES: &'static [(StopReason, &'static str, &'static str)] = &[
        (StopReason::StopKey, "stop_key", "정지 키를 눌렀습니다"),
        (StopReason::MouseMoved, "mouse_moved", "마우스를 움직였습니다"),
        (StopReason::FocusLost, "focus_lost", "로블록스 창이 앞에 있지 않습니다"),
        (StopReason::HeartbeatLost, "heartbeat_lost", "본체가 응답하지 않습니다"),
        (StopReason::ParentGone, "parent_gone", "본체가 종료됐습니다"),
        (StopReason::SendFailed, "send_failed", "Windows가 키 입력을 거부했습니다"),
        (StopReason::BadMessage, "bad_message", "알 수 없는 명령을 받았습니다"),
        (StopReason::Requested, "requested", "본체가 정지를 요청했습니다"),
    ];

    fn code(self) -> &'static str {
        Self::NAMES.iter().find(|n| n.0 == self).unwrap().1
    }

    pub fn describe(self) -> &'static str {
        Self::NAMES.iter().find(|n| n.0 == self).unwrap().2
    }
}

impl std::fmt::Display for StopReason {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.describe())
    }
}

impl std::error::Error for StopReason {}

impl Command {
    pub fn encode(&self) -> String {
        match self {
            Command::Ping => "ping".into(),
            Command::Arm { window } => format!("arm {window}"),
            Command::Hold { id, keys, ms } => {
                let keys: Vec<_> = keys.iter().map(|k| k.name()).collect();
                format!("hold {id} {} {ms}", keys.join("+"))
            }
            Command::Aim { x, y } => format!("aim {x} {y}"),
            Command::Disarm => "disarm".into(),
        }
    }

    pub fn parse(line: &str) -> Option<Command> {
        let parts: Vec<_> = line.split_whitespace().collect();
        Some(match parts.as_slice() {
            ["ping"] => Command::Ping,
            ["arm", window] => Command::Arm { window: window.parse().ok()? },
            ["hold", id, keys, ms] => Command::Hold {
                id: id.parse().ok()?,
                keys: keys.split('+').map(Key::parse).collect::<Option<_>>()?,
                ms: ms.parse().ok()?,
            },
            ["aim", x, y] => Command::Aim { x: x.parse().ok()?, y: y.parse().ok()? },
            ["disarm"] => Command::Disarm,
            _ => return None,
        })
    }
}

impl Event {
    pub fn encode(&self) -> String {
        match self {
            Event::Armed => "armed".into(),
            Event::Done { id } => format!("done {id}"),
            Event::Rejected { id } => format!("rejected {id}"),
            Event::Stopped(reason) => format!("stopped {}", reason.code()),
        }
    }

    pub fn parse(line: &str) -> Option<Event> {
        let parts: Vec<_> = line.split_whitespace().collect();
        Some(match parts.as_slice() {
            ["armed"] => Event::Armed,
            ["done", id] => Event::Done { id: id.parse().ok()? },
            ["rejected", id] => Event::Rejected { id: id.parse().ok()? },
            ["stopped", code] => Event::Stopped(StopReason::NAMES.iter().find(|n| n.1 == *code)?.0),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 명령을_보내고_그대로_읽는다() {
        for command in [
            Command::Ping,
            Command::Arm { window: -42 },
            Command::Hold { id: 7, keys: vec![Key::W, Key::D], ms: 320 },
            Command::Aim { x: 960, y: -400 },
            Command::Disarm,
        ] {
            assert_eq!(Command::parse(&command.encode()), Some(command));
        }
    }

    #[test]
    fn 이벤트를_보내고_그대로_읽는다() {
        let mut events = vec![Event::Armed, Event::Done { id: 1 }, Event::Rejected { id: 2 }];
        events.extend(StopReason::NAMES.iter().map(|n| Event::Stopped(n.0)));
        for event in events {
            assert_eq!(Event::parse(&event.encode()), Some(event));
        }
    }

    #[test]
    fn 잘못된_명령은_거부한다() {
        for line in ["", "hold 1 f4 100", "hold 1 w", "hold 1 w -5", "arm x", "ping 1"] {
            assert_eq!(Command::parse(line), None, "{line}");
        }
    }
}
