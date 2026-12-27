use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use bee_macro::capture::{Capture, Grab};
use bee_macro::config::{Config, Device};
use bee_macro::input::keys::Key;
use bee_macro::input::protocol::Event;
use bee_macro::input::{self, InputClient, WORKER_ARG, worker};
use bee_macro::route::{self, Step};
use bee_macro::window::{self, GameWindow};
use bee_macro::{brain, infer, perf, run};

const USAGE: &str = "\
사용법:
  bee-macro              환경을 점검하고 추론 장치와 인식 크기를 고릅니다 (키를 보내지 않음)
  bee-macro run                  채집을 시작합니다. 정지는 F8 또는 마우스 움직이기
  bee-macro record routes/이름.txt  벌집에서 필드까지 직접 걸어간 길을 저장합니다
  bee-macro play \"w 300; s 300\"   적은 대로 로블록스에 키를 보냅니다
  bee-macro snapshot 파일.bmp     지금 게임 화면을 저장합니다";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if let [WORKER_ARG, stop_vk, mouse_px] = args[..] {
        worker::run(stop_vk.parse()?, mouse_px.parse()?);
        return Ok(());
    }

    window::use_real_pixels();
    let exe = std::env::current_exe()?;
    let config = Config::load(&exe.with_file_name("bee-macro.toml"))?;
    match args[..] {
        [] => check(&config),
        ["run"] => run::run(&config, &exe, find_game()?),
        ["record", path] => record(&config, &exe, path),
        ["play", route] => play(&config, &exe, &route::parse(route)?),
        ["snapshot", path] => snapshot(path.as_ref()),
        _ => bail!("알 수 없는 명령입니다\n{USAGE}"),
    }
}

fn find_game() -> anyhow::Result<GameWindow> {
    let games = window::find_game();
    match games[..] {
        [] => bail!("로블록스 창을 찾지 못했습니다. 게임을 켠 뒤 다시 실행하세요"),
        [game] if game.minimized => bail!("로블록스 창이 최소화돼 있습니다"),
        [game] => Ok(game),
        _ => bail!("로블록스 창이 {}개입니다. 하나만 남겨 주세요", games.len()),
    }
}

fn check(config: &Config) -> anyhow::Result<()> {
    match find_game() {
        Ok(game) => {
            let c = game.client;
            println!("게임 창: {}x{} (위치 {}, {})", c.width(), c.height(), c.left, c.top);
            check_capture(&game)?;
        }
        Err(e) => println!(
            "게임 창: {e}\n        게임과 GPU를 나눠 쓰지 않아 아래 속도는 실제보다 빠르게 나옵니다"
        ),
    }

    println!("추론 속도:");
    let runtime = infer::Runtime::new()?;
    let mut measured = Vec::new();
    for (device, size) in perf::candidates(&config.performance, &infer::SIZES) {
        let label = format!("{} {size}px", name(device));
        match infer::measure(&runtime, device, size, config.performance.gpu_index) {
            Ok(m) => {
                println!("  {label:<14} 중앙값 {:5.1}ms, 95% {:5.1}ms", m.median_ms, m.p95_ms);
                measured.push(m);
            }
            Err(e) => println!("  {label:<14} 사용할 수 없음: {e}"),
        }
    }
    let choice = perf::choose(&config.performance, &measured)
        .context("쓸 수 있는 추론 장치가 없습니다. 설정에서 device를 지정했다면 지워 보세요")?;
    println!("선택: {}, {}px, 초당 최대 {}회", name(choice.device), choice.size, choice.hz);
    Ok(())
}

fn check_capture(game: &GameWindow) -> anyhow::Result<()> {
    let mut capture = Capture::new(&game.client)?;
    let mut times = Vec::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(1) {
        let before = Instant::now();
        match capture.grab(&game.client, 100)? {
            Grab::New(_) => times.push(before.elapsed().as_secs_f64() * 1000.0),
            Grab::Unchanged => {}
            Grab::Lost => capture = Capture::new(&game.client)?,
        }
    }
    println!("화면 캡처: 1초에 {}장", times.len());
    Ok(())
}

fn snapshot(path: &Path) -> anyhow::Result<()> {
    let game = find_game()?;
    let mut capture = Capture::new(&game.client)?;
    for _ in 0..20 {
        if let Grab::New(frame) = capture.grab(&game.client, 100)? {
            frame.save_bmp(path)?;
            return Ok(());
        }
    }
    bail!("게임 화면이 바뀌지 않아 가져오지 못했습니다")
}

fn play(config: &Config, exe: &Path, steps: &[Step]) -> anyhow::Result<()> {
    let game = find_game()?;
    let mut input = InputClient::spawn(exe, config.safety.stop_vk()?, config.safety.mouse_stop_px)?;
    if !window::bring_to_front(game.handle) {
        bail!("로블록스 창을 앞으로 가져오지 못했습니다. 직접 클릭한 뒤 다시 실행하세요");
    }
    input.arm(game.handle)?;
    let (x, y) = game.rest_point();
    input.aim(x, y)?;
    for step in steps {
        let id = if step.keys.is_empty() { None } else { Some(input.hold(&step.keys, step.ms)?) };
        let start = Instant::now();
        let length = Duration::from_millis(step.ms);
        loop {
            input.ping()?;
            match input.wait_event(Duration::from_millis(20)) {
                Some(Event::Done { id: done }) if Some(done) == id => break,
                Some(Event::Stopped(reason)) => bail!("멈췄습니다: {}", reason.describe()),
                Some(Event::Rejected { .. }) => bail!("키 입력이 거부됐습니다"),
                _ if id.is_none() && start.elapsed() >= length => break,
                _ if start.elapsed() > length + Duration::from_secs(2) => {
                    bail!("입력 담당이 응답하지 않습니다")
                }
                _ => {}
            }
        }
    }
    input.disarm()?;
    Ok(())
}

fn record(config: &Config, exe: &Path, path: &str) -> anyhow::Result<()> {
    let path = exe.with_file_name(path);
    if path.exists() {
        bail!("{}이 이미 있습니다. 다른 이름을 쓰거나 먼저 지워 주세요", path.display());
    }
    println!("벌집에서 시작하도록 캐릭터를 리셋합니다. 마우스를 움직이지 마세요.");
    play(config, exe, &brain::reset_steps())?;

    let stop_vk = config.safety.stop_vk()?;
    let stop_key = &config.safety.stop_key;
    println!("이제 필드까지 걸어가세요. 도착하면 {stop_key}를 누르세요.");
    println!("카메라는 마우스 대신 쉼표(,)와 마침표(.) 키로 돌려야 똑같이 재생됩니다.");
    let game = find_game()?;
    let start = Instant::now();
    let mut changes = vec![(0, Vec::new())];
    while !input::is_vk_down(stop_vk) {
        // 다른 창에 입력한 글자는 저장하지 않는다.
        let in_game = window::foreground() == game.handle;
        let down: Vec<Key> = Key::ALL
            .iter()
            .copied()
            .filter(|&k| in_game && k != Key::Click && k.is_down())
            .collect();
        if changes.last().is_some_and(|(_, keys)| *keys != down) {
            changes.push((start.elapsed().as_millis() as u64, down));
        }
        if start.elapsed() > Duration::from_secs(300) {
            bail!("5분이 지나 녹화를 그만둡니다");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    changes.push((start.elapsed().as_millis() as u64, Vec::new()));

    let steps = route::from_changes(&changes);
    if steps.is_empty() {
        bail!("누른 키가 없어 저장하지 않았습니다");
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(&path, route::format(&steps))?;
    println!("{}단계를 {}에 저장했습니다", steps.len(), path.display());
    println!("bee-macro.toml의 [gather] route에 이 파일 이름을 적으면 사용합니다");
    Ok(())
}

fn name(device: Device) -> &'static str {
    match device {
        Device::Gpu => "GPU(DirectML)",
        Device::Cpu => "CPU",
    }
}
