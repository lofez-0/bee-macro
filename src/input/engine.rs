//! 키를 언제 누르고 떼고 멈출지 정한다. Windows를 직접 부르지 않아 가짜 시간으로 시험할 수 있다.

use std::time::{Duration, Instant};

use super::keys::{Key, KeySink};
use super::protocol::{Command, Event, StopReason};

/// 본체 신호가 이만큼 끊기면 멈춘다.
pub const HEARTBEAT_TIMEOUT: Duration = Duration::from_millis(300);
/// 명령 하나가 키를 누를 수 있는 최대 시간.
pub const MAX_HOLD: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug)]
pub struct Sensors {
    pub foreground: isize,
    pub cursor: (i32, i32),
    /// 마우스 포인터 아래에 있는 창.
    pub under_cursor: isize,
    pub stop_key: bool,
}

struct Armed {
    window: isize,
    cursor: (i32, i32),
    last_ping: Instant,
}

struct Hold {
    id: u64,
    keys: Vec<Key>,
    until: Instant,
}

pub struct Engine<S: KeySink> {
    sink: S,
    mouse_stop_px: i32,
    armed: Option<Armed>,
    holds: Vec<Hold>,
    events: Vec<Event>,
}

impl<S: KeySink> Engine<S> {
    pub fn new(sink: S, mouse_stop_px: i32) -> Self {
        Self { sink, mouse_stop_px, armed: None, holds: Vec::new(), events: Vec::new() }
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// 다음으로 키를 떼야 하는 시각.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.holds.iter().map(|h| h.until).min()
    }

    pub fn handle(&mut self, command: Command, now: Instant, sensors: &Sensors) {
        match command {
            Command::Ping => {
                if let Some(armed) = &mut self.armed {
                    armed.last_ping = now;
                }
            }
            Command::Arm { window } => {
                self.release_all();
                self.armed = Some(Armed { window, cursor: sensors.cursor, last_ping: now });
                if let Some(reason) = self.danger(now, sensors) {
                    self.stop(reason);
                } else {
                    self.events.push(Event::Armed);
                }
            }
            Command::Hold { id, keys, ms } => {
                // 키를 누르기 직전에 한 번 더 확인한다.
                if let Some(reason) = self.danger(now, sensors) {
                    self.stop(reason);
                }
                let length = Duration::from_millis(ms);
                // 다른 창이나 알림을 누르지 않도록 포인터가 게임 위에 있을 때만 클릭한다.
                let bad_click = keys.contains(&Key::Click)
                    && self.armed.as_ref().is_some_and(|a| a.window != sensors.under_cursor);
                if self.armed.is_none() || keys.is_empty() || length > MAX_HOLD || bad_click {
                    self.events.push(Event::Rejected { id });
                    return;
                }
                let fresh: Vec<Key> = keys.iter().copied().filter(|&k| !self.is_held(k)).collect();
                self.holds.push(Hold { id, keys, until: now + length });
                for key in fresh {
                    if !self.sink.send(key, true) {
                        self.stop(StopReason::SendFailed);
                        return;
                    }
                }
            }
            Command::Aim { x, y } => {
                if let Some(reason) = self.danger(now, sensors) {
                    self.stop(reason);
                }
                if self.armed.is_some() {
                    if self.sink.aim(x, y) {
                        // 스스로 옮긴 것을 사용자가 움직인 것으로 착각하지 않게 한다.
                        self.armed.as_mut().unwrap().cursor = (x, y);
                    } else {
                        self.stop(StopReason::SendFailed);
                    }
                }
            }
            Command::Disarm => self.stop(StopReason::Requested),
        }
    }

    pub fn tick(&mut self, now: Instant, sensors: &Sensors) {
        if let Some(reason) = self.danger(now, sensors) {
            self.stop(reason);
            return;
        }
        let (done, active) =
            std::mem::take(&mut self.holds).into_iter().partition(|h: &Hold| h.until <= now);
        self.holds = active;
        for hold in done {
            for key in hold.keys {
                if !self.is_held(key) {
                    self.sink.send(key, false);
                }
            }
            self.events.push(Event::Done { id: hold.id });
        }
    }

    /// 모든 키를 떼고 다시 Arm을 받을 때까지 입력을 막는다.
    pub fn stop(&mut self, reason: StopReason) {
        self.release_all();
        self.armed = None;
        self.events.push(Event::Stopped(reason));
    }

    fn danger(&self, now: Instant, sensors: &Sensors) -> Option<StopReason> {
        let armed = self.armed.as_ref()?;
        let moved = (sensors.cursor.0 - armed.cursor.0)
            .abs()
            .max((sensors.cursor.1 - armed.cursor.1).abs());
        if sensors.stop_key {
            Some(StopReason::StopKey)
        } else if sensors.foreground != armed.window {
            Some(StopReason::FocusLost)
        } else if moved > self.mouse_stop_px {
            Some(StopReason::MouseMoved)
        } else if now.duration_since(armed.last_ping) > HEARTBEAT_TIMEOUT {
            Some(StopReason::HeartbeatLost)
        } else {
            None
        }
    }

    fn is_held(&self, key: Key) -> bool {
        self.holds.iter().any(|h| h.keys.contains(&key))
    }

    fn release_all(&mut self) {
        for hold in std::mem::take(&mut self.holds) {
            for key in hold.keys {
                self.sink.send(key, false);
            }
        }
    }
}

impl<S: KeySink> Drop for Engine<S> {
    fn drop(&mut self) {
        self.release_all();
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::HashSet, rc::Rc};

    use super::*;

    #[derive(Clone, Default)]
    struct Fake {
        down: Rc<RefCell<HashSet<&'static str>>>,
        broken: Rc<RefCell<bool>>,
    }

    impl KeySink for Fake {
        fn send(&mut self, key: Key, down: bool) -> bool {
            if down && *self.broken.borrow() {
                return false;
            }
            if down {
                self.down.borrow_mut().insert(key.name());
            } else {
                self.down.borrow_mut().remove(key.name());
            }
            true
        }

        fn aim(&mut self, _: i32, _: i32) -> bool {
            true
        }
    }

    const GAME: isize = 100;
    const OK: Sensors =
        Sensors { foreground: GAME, cursor: (500, 500), under_cursor: GAME, stop_key: false };

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn hold(id: u64, keys: &[Key], ms: u64) -> Command {
        Command::Hold { id, keys: keys.to_vec(), ms }
    }

    /// W를 5초 누르고 있는 상태에서 시작한다.
    fn holding() -> (Engine<Fake>, Fake, Instant) {
        let fake = Fake::default();
        let mut engine = Engine::new(fake.clone(), 40);
        let t = Instant::now();
        engine.handle(Command::Arm { window: GAME }, t, &OK);
        engine.handle(hold(1, &[Key::W], 5000), t, &OK);
        assert_eq!(engine.take_events(), [Event::Armed]);
        assert!(fake.down.borrow().contains("w"));
        (engine, fake, t)
    }

    fn assert_stops(sensors: Sensors, after: Duration, reason: StopReason) {
        let (mut engine, fake, t) = holding();
        engine.tick(t + after, &sensors);
        assert!(fake.down.borrow().is_empty(), "{reason:?}");
        assert_eq!(engine.take_events(), [Event::Stopped(reason)]);
        // 멈춘 뒤에는 다시 Arm을 받기 전까지 아무 키도 누르지 않는다.
        engine.handle(hold(2, &[Key::W], 100), t + after, &OK);
        assert!(fake.down.borrow().is_empty());
        assert_eq!(engine.take_events(), [Event::Rejected { id: 2 }]);
    }

    #[test]
    fn 위험_신호마다_키를_떼고_멈춘다() {
        assert_stops(Sensors { stop_key: true, ..OK }, ms(1), StopReason::StopKey);
        assert_stops(Sensors { foreground: 7, ..OK }, ms(1), StopReason::FocusLost);
        assert_stops(Sensors { cursor: (541, 500), ..OK }, ms(1), StopReason::MouseMoved);
        assert_stops(OK, ms(301), StopReason::HeartbeatLost);
    }

    #[test]
    fn 작은_마우스_떨림은_무시한다() {
        let (mut engine, fake, t) = holding();
        engine.tick(t + ms(1), &Sensors { cursor: (540, 460), ..OK });
        assert!(fake.down.borrow().contains("w"));
    }

    #[test]
    fn 신호가_이어지면_정해진_시각에_뗀다() {
        let (mut engine, fake, t) = holding();
        for n in (100..5000).step_by(100) {
            engine.handle(Command::Ping, t + ms(n), &OK);
            engine.tick(t + ms(n), &OK);
        }
        assert!(fake.down.borrow().contains("w"));
        assert_eq!(engine.next_deadline(), Some(t + ms(5000)));
        engine.tick(t + ms(5000), &OK);
        assert!(fake.down.borrow().is_empty());
        assert_eq!(engine.take_events(), [Event::Done { id: 1 }]);
    }

    #[test]
    fn 겹친_명령은_마지막_것이_끝날_때_뗀다() {
        let (mut engine, fake, t) = holding();
        engine.handle(hold(2, &[Key::W, Key::D], 100), t, &OK);
        engine.tick(t + ms(100), &OK);
        assert_eq!(*fake.down.borrow(), HashSet::from(["w"]));
        assert_eq!(engine.take_events(), [Event::Done { id: 2 }]);
    }

    #[test]
    fn 허용하지_않은_명령은_키를_누르지_않는다() {
        let fake = Fake::default();
        let mut engine = Engine::new(fake.clone(), 40);
        let t = Instant::now();
        engine.handle(hold(1, &[Key::W], 100), t, &OK);
        engine.handle(Command::Arm { window: GAME }, t, &Sensors { foreground: 7, ..OK });
        engine.handle(hold(2, &[Key::W], 100), t, &OK);
        engine.handle(Command::Arm { window: GAME }, t, &OK);
        engine.handle(hold(3, &[Key::W], 10_001), t, &OK);
        assert!(fake.down.borrow().is_empty());
        assert_eq!(
            engine.take_events(),
            [
                Event::Rejected { id: 1 },
                Event::Stopped(StopReason::FocusLost),
                Event::Rejected { id: 2 },
                Event::Armed,
                Event::Rejected { id: 3 },
            ]
        );
    }

    #[test]
    fn 창이_바뀐_직후의_명령은_누르기_전에_막는다() {
        let (mut engine, fake, t) = holding();
        engine.handle(hold(2, &[Key::D], 100), t, &Sensors { foreground: 7, ..OK });
        assert!(fake.down.borrow().is_empty());
    }

    #[test]
    fn 키_입력이_거부되면_멈춘다() {
        let (mut engine, fake, t) = holding();
        *fake.broken.borrow_mut() = true;
        engine.handle(hold(2, &[Key::D], 100), t, &OK);
        assert!(fake.down.borrow().is_empty());
        assert_eq!(engine.take_events(), [Event::Stopped(StopReason::SendFailed)]);
    }

    #[test]
    fn 스스로_옮긴_마우스에는_멈추지_않는다() {
        let (mut engine, fake, t) = holding();
        engine.handle(Command::Aim { x: 900, y: 900 }, t, &OK);
        engine.tick(t, &Sensors { cursor: (900, 900), ..OK });
        assert!(fake.down.borrow().contains("w"));
        engine.tick(t, &OK);
        assert_eq!(engine.take_events(), [Event::Stopped(StopReason::MouseMoved)]);
    }

    #[test]
    fn 게임_위가_아니면_클릭하지_않는다() {
        let (mut engine, fake, t) = holding();
        engine.handle(hold(2, &[Key::Click], 100), t, &Sensors { under_cursor: 7, ..OK });
        assert!(!fake.down.borrow().contains("click"));
        engine.handle(hold(3, &[Key::Click], 100), t, &OK);
        assert!(fake.down.borrow().contains("click"));
        assert_eq!(engine.take_events(), [Event::Rejected { id: 2 }]);
    }

    #[test]
    fn 엔진이_사라지면_키를_뗀다() {
        let (engine, fake, _) = holding();
        drop(engine);
        assert!(fake.down.borrow().is_empty());
    }
}
