//! 캡처, 판단, 입력, 표시를 이어 채집을 돌린다.

use std::cmp::Ordering::{Equal, Greater, Less};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};

use crate::brain::{Brain, Phase};
use crate::capture::{Capture, Grab};
use crate::config::Config;
use crate::input::InputClient;
use crate::input::protocol::{Event, StopReason};
use crate::overlay::{Mark, Overlay, View};
use crate::route::{self, Step};
use crate::vision::{self, Hive, Seen};
use crate::window::{self, Area, GameWindow};

const LOOKS_PER_SECOND: u32 = 20;
const USER_STOPS: [StopReason; 3] =
    [StopReason::StopKey, StopReason::MouseMoved, StopReason::FocusLost];
/// 이보다 오래된 화면으로는 판단하지 않는다.
const STALE: Duration = Duration::from_secs(3);

#[derive(Clone, Copy)]
struct Look {
    seen: Seen,
    at: Instant,
    per_second: u32,
}

/// 표시 화면을 새로 고치는 함수. 마지막 값은 지금 하는 동작과 시작한 때.
type Show<'a> = &'a dyn Fn(&Brain, Option<Look>, Option<(&Step, Instant)>);

/// 화면을 계속 읽어 최신 결과만 남기는 스레드.
struct Eyes {
    latest: Arc<Mutex<Option<Look>>>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Eyes {
    fn open(client: Area) -> Self {
        let latest = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, quit) = (latest.clone(), stop.clone());
        let thread = thread::spawn(move || {
            while !quit.load(Ordering::Relaxed) {
                // 화면 모드가 바뀌면 캡처가 끊기므로 새로 만든다.
                if let Err(e) = watch(client, &shared, &quit) {
                    eprintln!("화면 읽기 다시 시도: {e:#}");
                    thread::sleep(Duration::from_millis(500));
                }
            }
        });
        Self { latest, stop, thread: Some(thread) }
    }

    fn look(&self) -> Option<Look> {
        *self.latest.lock().unwrap()
    }
}

impl Drop for Eyes {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn watch(client: Area, latest: &Mutex<Option<Look>>, stop: &AtomicBool) -> anyhow::Result<()> {
    let middle = client.left + client.width() / 2;
    let hud = vision::HUD;
    let area = Area {
        left: (middle + hud.x0).max(client.left),
        top: client.top + hud.y0,
        right: (middle + hud.x1).min(client.right),
        bottom: (client.top + hud.y1).min(client.bottom),
    };
    let mut capture = Capture::new(&client)?;
    let origin = (middle - area.left.max(capture.screen().left), 0);
    let gap = Duration::from_secs(1) / LOOKS_PER_SECOND;
    let (mut count, mut per_second, mut second) = (0, 0, Instant::now());
    while !stop.load(Ordering::Relaxed) {
        let start = Instant::now();
        match capture.grab(&area, 200)? {
            Grab::New(frame) => {
                let seen = vision::read(&frame, origin);
                count += 1;
                *latest.lock().unwrap() = Some(Look { seen, at: Instant::now(), per_second });
            }
            Grab::Unchanged => {}
            Grab::Lost => return Ok(()),
        }
        if second.elapsed() >= Duration::from_secs(1) {
            (per_second, count, second) = (count, 0, Instant::now());
        }
        thread::sleep(gap.saturating_sub(start.elapsed()));
    }
    Ok(())
}

pub fn run(config: &Config, exe: &Path, game: GameWindow) -> anyhow::Result<()> {
    let route_path = exe.with_file_name(&config.gather.route);
    let route = match std::fs::read_to_string(&route_path) {
        Ok(text) => route::parse(text.trim_start_matches('\u{feff}'))
            .with_context(|| format!("{} 경로가 잘못됐습니다", route_path.display()))?,
        Err(_) => bail!(
            "경로 파일 {}이 없습니다. \"bee-macro record {}\"로 녹화하세요",
            route_path.display(),
            config.gather.route
        ),
    };
    if route.is_empty() {
        bail!("경로 파일 {}이 비어 있습니다", route_path.display());
    }

    let overlay = config.overlay.enabled.then(|| Overlay::start(config.overlay.show_in_capture));
    let eyes = Eyes::open(game.client);
    let mut input = InputClient::spawn(exe, config.safety.stop_vk()?, config.safety.mouse_stop_px)?;
    if !window::bring_to_front(game.handle) {
        bail!("로블록스 창을 앞으로 가져오지 못했습니다. 직접 클릭한 뒤 다시 실행하세요");
    }
    input.arm(game.handle)?;
    let (x, y) = game.rest_point();
    input.aim(x, y)?;

    let started = Instant::now();
    let mut brain = Brain::new(config.gather.clone(), route, started);
    let show = |brain: &Brain, look: Option<Look>, step: Option<(&Step, Instant)>| {
        if let Some(overlay) = &overlay {
            overlay.update(|view| {
                describe(view, brain, look, step);
                view.game = Some(game.client);
                let minutes = started.elapsed().as_secs() / 60;
                let stop_key = &config.safety.stop_key;
                view.footer = format!(
                    "{}바퀴 · {minutes}분째 · 정지: {stop_key} 또는 마우스",
                    brain.cycles()
                );
            });
        }
    };
    let result = drive(&mut brain, &eyes, &mut input, &show);
    // 멈춘 이유가 결과보다 먼저 보이도록 키부터 뗀다.
    let _ = input.disarm();
    if let Err(e) = &result {
        brain.halt(&e.to_string(), Instant::now());
    }
    show(&brain, eyes.look(), None);
    println!("{}바퀴를 돌고 멈췄습니다: {}", brain.cycles(), brain.reason());
    if overlay.is_some() {
        thread::sleep(Duration::from_secs(5));
    }
    // 사용자가 멈춘 것은 오류가 아니다.
    match result {
        Err(e) if e.downcast_ref().is_some_and(|r| USER_STOPS.contains(r)) => Ok(()),
        result => result,
    }
}

fn drive(
    brain: &mut Brain,
    eyes: &Eyes,
    input: &mut InputClient,
    show: Show,
) -> anyhow::Result<()> {
    let start = Instant::now();
    let mut last_phase = None;
    loop {
        // 첫 화면이 올 때까지, 또는 화면이 끊긴 동안 기다린다.
        let look = loop {
            input.ping()?;
            match eyes.look() {
                Some(look) if look.at.elapsed() < STALE => break look,
                look if look.map_or(start, |l| l.at).elapsed() > STALE * 3 => {
                    bail!("게임 화면을 읽지 못했습니다")
                }
                _ => {}
            }
            check(input.wait_event(Duration::from_millis(20)))?;
        };
        let Some(step) = brain.next(&look.seen, Instant::now()) else { return Ok(()) };
        if last_phase != Some(brain.phase()) {
            last_phase = Some(brain.phase());
            println!(
                "[{:>5.1}초] {}: {}",
                start.elapsed().as_secs_f32(),
                brain.phase().label(),
                brain.reason()
            );
        }

        let begin = Instant::now();
        let length = Duration::from_millis(step.ms);
        let id = if step.keys.is_empty() { None } else { Some(input.hold(&step.keys, step.ms)?) };
        loop {
            input.ping()?;
            show(brain, eyes.look(), Some((&step, begin)));
            let left = length.saturating_sub(begin.elapsed());
            let pause = if id.is_none() { left } else { Duration::MAX };
            match check(input.wait_event(pause.min(Duration::from_millis(20))))? {
                Some(Event::Done { id: done }) if Some(done) == id => break,
                Some(Event::Rejected { .. }) => bail!("키 입력이 거부됐습니다"),
                _ if id.is_none() && begin.elapsed() >= length => break,
                _ if begin.elapsed() > length + Duration::from_secs(2) => {
                    bail!("입력 담당이 응답하지 않습니다")
                }
                _ => {}
            }
        }
    }
}

fn check(event: Option<Event>) -> anyhow::Result<Option<Event>> {
    match event {
        Some(Event::Stopped(reason)) => Err(reason.into()),
        event => Ok(event),
    }
}

fn describe(view: &mut View, brain: &Brain, look: Option<Look>, step: Option<(&Step, Instant)>) {
    view.state = brain.phase().label().into();
    view.running = brain.phase() != Phase::Halted;
    view.reason = brain.reason().into();

    if let Some(look) = look {
        view.bag = look.seen.bag;
        view.hive = hive_label(look.seen.hive).into();
        view.pollen = match brain.idle(Instant::now()).as_secs() {
            0..3 => "꽃가루: 바뀌는 중".into(),
            idle => format!("꽃가루: {idle}초째 그대로"),
        };
        view.speed =
            format!("화면 읽기 초당 {}회, {}ms 전", look.per_second, look.at.elapsed().as_millis());
        view.marks.clear();
        if let Some(bag) = look.seen.bag {
            let label = format!("가방 {:.0}%", bag * 100.0);
            view.marks.push(Mark { region: vision::BAG_BOX, label, good: true });
        }
        if look.seen.hive != Hive::Away {
            let label = hive_label(look.seen.hive).into();
            view.marks.push(Mark { region: vision::HIVE_BOX, label, good: true });
        }
    }

    let now = step.map(|(s, _)| s.clone());
    view.next = now.iter().chain(brain.upcoming()).take(4).map(describe_step).collect();

    match brain.path() {
        Some((steps, at)) => {
            let points = route::points(steps);
            view.path_name =
                if brain.phase() == Phase::Gather { "채집 패턴" } else { "벌집 → 필드" }.into();
            // at번째 단계를 하고 있으면 그 앞 점까지는 지나왔다.
            let from = points[at.saturating_sub(1).min(points.len() - 1)];
            view.position = step.map(|(step, begin)| {
                let part =
                    (begin.elapsed().as_secs_f32() * 1000.0 / step.ms.max(1) as f32).min(1.0);
                let (dx, dy) = step.movement();
                (from.0 + dx * part, from.1 + dy * part)
            });
            view.path_done = at;
            view.path = points;
        }
        None => {
            view.path_name = "이동하지 않음".into();
            view.path.clear();
            view.path_done = 0;
            view.position = None;
        }
    }
}

fn hive_label(hive: Hive) -> &'static str {
    match hive {
        Hive::Away => "앞에 없음",
        Hive::Ready => "변환 가능",
        Hive::Converting => "변환 중",
        Hive::Empty => "변환 끝",
    }
}

fn describe_step(step: &Step) -> String {
    let (x, y) = step.movement();
    let arrow = match (x.partial_cmp(&0.0), y.partial_cmp(&0.0)) {
        (Some(Equal), Some(Greater)) => "↑",
        (Some(Equal), Some(Less)) => "↓",
        (Some(Greater), Some(Equal)) => "→",
        (Some(Less), Some(Equal)) => "←",
        (Some(Greater), Some(Greater)) => "↗",
        (Some(Greater), Some(Less)) => "↘",
        (Some(Less), Some(Greater)) => "↖",
        (Some(Less), Some(Less)) => "↙",
        _ => "",
    };
    let seconds = step.ms as f32 / 1000.0;
    if !arrow.is_empty() {
        format!("{arrow} {seconds:.1}초")
    } else if step.keys.is_empty() {
        format!("대기 {seconds:.1}초")
    } else {
        step.label().to_uppercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 동작을_알아보기_쉽게_적는다() {
        let text = |s: &str| describe_step(&route::parse(s).unwrap()[0]);
        assert_eq!(text("click+d 600"), "→ 0.6초");
        assert_eq!(text("w+a 300"), "↖ 0.3초");
        assert_eq!(text("wait 1500"), "대기 1.5초");
        assert_eq!(text("e 80"), "E");
    }
}
