//! 지금 상태와 다음에 할 동작을 정한다. 화면이나 입력을 직접 다루지 않아 게임 없이 시험한다.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::config::Gather;
use crate::input::keys::Key;
use crate::route::{self, Step};
use crate::vision::{Hive, Seen};

/// 리셋한 뒤 벌집이 보일 때까지 기다리는 시간.
const RESPAWN_TIMEOUT: Duration = Duration::from_secs(20);
const CONVERT_TIMEOUT: Duration = Duration::from_secs(600);
/// 채집 중 가방 숫자가 이만큼 그대로면 필드를 벗어난 것으로 본다.
const NO_POLLEN_TIMEOUT: Duration = Duration::from_secs(60);
const HUD_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RETRIES: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Reset,
    AwaitHive,
    Convert,
    Travel,
    Gather,
    Halted,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Reset => "벌집으로 돌아가는 중",
            Phase::AwaitHive => "벌집 도착 확인 중",
            Phase::Convert => "꿀 만드는 중",
            Phase::Travel => "필드로 가는 중",
            Phase::Gather => "채집 중",
            Phase::Halted => "멈춤",
        }
    }
}

pub struct Brain {
    config: Gather,
    route: Vec<Step>,
    pattern: Vec<Step>,
    phase: Phase,
    since: Instant,
    reason: String,
    queue: VecDeque<Step>,
    cycles: u32,
    /// 연속으로 실패한 횟수. 한 바퀴를 마치면 0으로 돌아간다.
    retries: u32,
    presses: u32,
    full_reads: u32,
    last_bag: Option<f32>,
    last_text: u64,
    bag_changed: Instant,
    hud_seen: Instant,
}

impl Brain {
    pub fn new(config: Gather, route: Vec<Step>, now: Instant) -> Self {
        let mut pattern =
            route::snake(config.pattern_width_ms, config.pattern_gap_ms, config.pattern_rows);
        for step in &mut pattern {
            step.keys.insert(0, Key::Click);
        }
        let mut brain = Self {
            config,
            route,
            pattern,
            phase: Phase::Reset,
            since: now,
            reason: String::new(),
            queue: VecDeque::new(),
            cycles: 0,
            retries: 0,
            presses: 0,
            full_reads: 0,
            last_bag: None,
            last_text: 0,
            bag_changed: now,
            hud_seen: now,
        };
        brain.reset("출발 위치를 맞추려고 벌집에서 시작", now);
        brain
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// 꽃가루 숫자가 마지막으로 바뀐 뒤 지난 시간.
    pub fn idle(&self, now: Instant) -> Duration {
        now - self.bag_changed
    }

    pub fn cycles(&self) -> u32 {
        self.cycles
    }

    pub fn upcoming(&self) -> impl Iterator<Item = &Step> {
        self.queue.iter()
    }

    /// 지금 따라가는 경로 전체와 그중 끝낸(또는 하고 있는) 단계 수.
    pub fn path(&self) -> Option<(&[Step], usize)> {
        let steps = match self.phase {
            Phase::Travel => &self.route,
            Phase::Gather => &self.pattern,
            _ => return None,
        };
        Some((steps, steps.len() - self.queue.len().min(steps.len())))
    }

    /// 앞 동작이 끝날 때마다 부른다. None이면 더 할 일이 없다.
    pub fn next(&mut self, seen: &Seen, now: Instant) -> Option<Step> {
        self.watch(seen, now);
        // 바뀌는 상태마다 한 번씩만 돌면 충분하다.
        for _ in 0..8 {
            if self.phase == Phase::Halted {
                return None;
            }
            if self.phase == Phase::Gather {
                self.check_gather(now);
            }
            if let Some(step) = self.queue.pop_front() {
                return Some(step);
            }
            if let Some(step) = self.decide(seen, now) {
                return Some(step);
            }
        }
        Some(wait(100))
    }

    pub fn halt(&mut self, reason: &str, now: Instant) {
        self.enter(Phase::Halted, reason, now);
    }

    fn watch(&mut self, seen: &Seen, now: Instant) {
        let Some(bag) = seen.bag else { return };
        self.hud_seen = now;
        self.last_bag = Some(bag);
        // 꽃가루를 바로 꿀로 바꾸는 벌집은 막대가 0%에 머문다. 그래서 숫자가 바뀌는지를 본다.
        if self.last_text != seen.bag_text {
            self.last_text = seen.bag_text;
            self.bag_changed = now;
        }
        self.full_reads = if bag >= self.config.full_at { self.full_reads + 1 } else { 0 };
    }

    fn check_gather(&mut self, now: Instant) {
        let percent = self.last_bag.unwrap_or(0.0) * 100.0;
        if self.full_reads >= 2 {
            self.cycles += 1;
            self.retries = 0;
            self.reset(&format!("가방이 {percent:.0}% 차서 돌아감"), now);
        } else if now - self.since >= Duration::from_secs(self.config.max_minutes as u64 * 60) {
            self.cycles += 1;
            self.retries = 0;
            self.reset(&format!("{}분 동안 채집해서 돌아감", self.config.max_minutes), now);
        } else if now - self.hud_seen > HUD_TIMEOUT {
            self.halt("가방 막대가 보이지 않습니다. 게임 화면을 확인하세요", now);
        } else if now - self.bag_changed.max(self.since) > NO_POLLEN_TIMEOUT {
            self.retry("꽃가루가 늘지 않아 다시 출발", now);
        }
    }

    /// 할 동작이 비었을 때 다음 상태를 정한다.
    fn decide(&mut self, seen: &Seen, now: Instant) -> Option<Step> {
        let waited = now - self.since;
        match self.phase {
            Phase::Reset => self.enter(Phase::AwaitHive, "벌집 안내 문구를 찾는 중", now),
            Phase::AwaitHive => {
                if seen.hive != Hive::Away {
                    self.presses = 0;
                    self.enter(Phase::Convert, "벌집 앞에 도착", now);
                } else if waited > RESPAWN_TIMEOUT {
                    self.retry("벌집이 보이지 않아 다시 시도", now);
                } else {
                    return Some(wait(100));
                }
            }
            Phase::Convert => match seen.hive {
                Hive::Empty if self.route.is_empty() => {
                    self.halt("가는 길이 없습니다. record로 먼저 녹화하세요", now)
                }
                Hive::Empty => {
                    self.enter(Phase::Travel, "꿀을 다 만들어서 출발", now);
                    self.queue = self.route.iter().cloned().collect();
                }
                Hive::Converting if waited < CONVERT_TIMEOUT => {
                    self.reason = format!("꽃가루를 꿀로 바꾸는 중 ({}초)", waited.as_secs());
                    return Some(wait(200));
                }
                Hive::Converting => self.retry("꿀 만들기가 너무 오래 걸려 다시 시도", now),
                Hive::Ready if self.presses < 5 => {
                    self.presses += 1;
                    self.reason = "E를 눌러 꿀 만들기 시작".into();
                    // 화면이 바뀌기 전에 다시 누르면 취소되므로 충분히 기다린다.
                    self.queue = [Step::new(&[Key::E], 80), wait(1500)].into();
                }
                Hive::Ready => self.retry("꿀 만들기가 시작되지 않아 다시 시도", now),
                Hive::Away if waited > Duration::from_secs(5) => {
                    self.retry("벌집 앞에서 벗어나 다시 시도", now)
                }
                Hive::Away => return Some(wait(100)),
            },
            Phase::Travel => {
                self.enter(Phase::Gather, "필드에 도착", now);
                self.full_reads = 0;
            }
            Phase::Gather => {
                self.reason = "정해진 패턴으로 채집".into();
                self.queue = self.pattern.iter().cloned().collect();
            }
            Phase::Halted => {}
        }
        None
    }

    fn retry(&mut self, reason: &str, now: Instant) {
        self.retries += 1;
        if self.retries > MAX_RETRIES {
            self.halt(&format!("{MAX_RETRIES}번 다시 해도 안 됩니다: {reason}"), now);
        } else {
            self.reset(&format!("{reason} ({}/{MAX_RETRIES})", self.retries), now);
        }
    }

    fn reset(&mut self, reason: &str, now: Instant) {
        self.enter(Phase::Reset, reason, now);
        self.queue = reset_steps().into();
    }

    fn enter(&mut self, phase: Phase, reason: &str, now: Instant) {
        self.phase = phase;
        self.since = now;
        self.reason = reason.into();
        self.queue.clear();
    }
}

/// 로블록스 메뉴로 캐릭터를 리셋한다. 벌집 앞에서, 벌집을 바라보며 다시 태어난다.
pub fn reset_steps() -> Vec<Step> {
    let key = |k| Step::new(&[k], 60);
    vec![key(Key::Esc), wait(250), key(Key::R), wait(250), key(Key::Enter), wait(6000)]
}

fn wait(ms: u64) -> Step {
    Step::new(&[], ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 시간을 건너뛰며 brain을 돌리는 가짜 게임.
    struct Game {
        brain: Brain,
        now: Instant,
        seen: Seen,
        sent: Vec<String>,
        text: u64,
        /// 꽃가루가 들어와 숫자가 계속 바뀌는지.
        collecting: bool,
    }

    impl Game {
        fn new(route: &str) -> Self {
            let now = Instant::now();
            let brain = Brain::new(Gather::default(), route::parse(route).unwrap(), now);
            Self {
                brain,
                now,
                seen: see(0.0, Hive::Away),
                sent: Vec::new(),
                text: 0,
                collecting: true,
            }
        }

        fn step(&mut self) -> bool {
            let Some(step) = self.brain.next(&self.seen, self.now) else { return false };
            if self.collecting && self.brain.phase() == Phase::Gather {
                self.text += 1;
            }
            self.seen.bag_text = self.text;
            self.now += Duration::from_millis(step.ms.max(1));
            if !step.keys.is_empty() {
                self.sent.push(step.label());
            }
            true
        }

        /// 그 상태가 될 때까지 돌린다.
        fn until(&mut self, phase: Phase) {
            for _ in 0..20_000 {
                if self.brain.phase() == phase {
                    return;
                }
                self.step();
            }
            panic!("{phase:?}가 되지 않음: {:?} {}", self.brain.phase(), self.brain.reason());
        }

        fn gathering() -> Self {
            let mut game = Self::new("w 1000");
            game.until(Phase::AwaitHive);
            game.seen = see(0.0, Hive::Empty);
            game.until(Phase::Travel);
            game.seen = see(0.0, Hive::Away);
            game.until(Phase::Gather);
            game
        }
    }

    fn see(bag: f32, hive: Hive) -> Seen {
        Seen { bag: Some(bag), bag_text: 0, hive }
    }

    #[test]
    fn 한_바퀴를_돈다() {
        let mut game = Game::gathering();
        // 필드에 도착하면 바로 첫 채집 동작이 나온다.
        assert_eq!(game.sent, ["esc", "r", "enter", "w", "click+d"]);
        game.seen.bag = Some(0.5);
        for _ in 0..20 {
            assert!(game.step());
        }
        assert_eq!(game.brain.phase(), Phase::Gather);
        assert!(game.sent[4..].iter().all(|k| k.starts_with("click+")));

        game.sent.clear();
        game.seen.bag = Some(0.97);
        game.until(Phase::AwaitHive);
        assert!(game.sent.ends_with(&["esc".into(), "r".into(), "enter".into()]));
        assert_eq!(game.brain.cycles(), 1);

        game.sent.clear();
        game.seen = see(0.97, Hive::Ready);
        game.until(Phase::Convert);
        game.step();
        assert_eq!(game.sent, ["e"]);
        game.seen.hive = Hive::Converting;
        for _ in 0..50 {
            game.step();
        }
        // 바꾸는 중에 E를 다시 누르면 취소된다.
        assert_eq!(game.sent, ["e"]);
        game.seen = see(0.0, Hive::Empty);
        game.until(Phase::Travel);
    }

    #[test]
    fn 한_번_잘못_읽은_것으로는_돌아가지_않는다() {
        let mut game = Game::gathering();
        game.seen.bag = Some(1.0);
        game.step();
        game.seen.bag = Some(0.3);
        for _ in 0..5 {
            game.step();
        }
        assert_eq!(game.brain.phase(), Phase::Gather);
    }

    #[test]
    fn 오래_채집하면_덜_차도_돌아간다() {
        let mut game = Game::gathering();
        let start = game.now;
        // 막대가 0%에 머물러도 숫자가 바뀌면 채집하는 것이다.
        while game.brain.phase() == Phase::Gather {
            game.step();
        }
        assert_eq!(game.brain.phase(), Phase::Reset);
        // start는 첫 채집 동작 하나가 끝난 뒤라 그만큼 짧다.
        assert!(game.now - start >= Duration::from_secs(599));
        assert_eq!(game.brain.cycles(), 1);
    }

    #[test]
    fn 꽃가루가_늘지_않으면_몇_번만_다시_해_본다() {
        let mut game = Game::gathering();
        game.collecting = false;
        for _ in 0..MAX_RETRIES {
            game.until(Phase::AwaitHive);
            game.seen = see(0.0, Hive::Empty);
            game.until(Phase::Travel);
            game.seen = see(0.0, Hive::Away);
            game.until(Phase::Gather);
        }
        game.until(Phase::Halted);
        assert!(!game.step());
        assert_eq!(game.brain.cycles(), 0);
    }

    #[test]
    fn 벌집을_못_찾으면_결국_멈춘다() {
        let mut game = Game::new("w 1000");
        game.until(Phase::Halted);
        assert_eq!(game.sent.iter().filter(|k| *k == "esc").count(), 1 + MAX_RETRIES as usize);
    }

    #[test]
    fn 가방_막대가_사라지면_멈춘다() {
        let mut game = Game::gathering();
        game.seen.bag = None;
        game.until(Phase::Halted);
        assert!(game.brain.reason().contains("막대"));
    }

    #[test]
    fn 경로가_없으면_멈추고_알려_준다() {
        let mut game = Game::new("");
        game.seen = see(0.0, Hive::Empty);
        game.until(Phase::Halted);
        assert!(game.brain.reason().contains("record"));
    }

    #[test]
    fn 표시할_경로와_진행_위치를_알려_준다() {
        let mut game = Game::gathering();
        assert_eq!(game.brain.path().unwrap().1, 1);
        game.step();
        let (steps, at) = game.brain.path().unwrap();
        assert_eq!((steps.len(), at), (game.brain.pattern.len(), 2));
    }
}
