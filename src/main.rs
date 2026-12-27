use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use bee_macro::capture::{Capture, Grab};
use bee_macro::config::{Config, Device};
use bee_macro::input::keys::Key;
use bee_macro::input::protocol::Event;
use bee_macro::input::{InputClient, WORKER_ARG, worker};
use bee_macro::window::{self, GameWindow};
use bee_macro::{infer, perf};

const USAGE: &str = "\
사용법:
  bee-macro              환경을 점검하고 추론 장치와 인식 크기를 고릅니다 (키를 보내지 않음)
  bee-macro input-test   로블록스에서 앞뒤로 0.3초씩 움직여 키 입력을 확인합니다";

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
        ["input-test"] => input_test(&config, &exe),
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

fn input_test(config: &Config, exe: &std::path::Path) -> anyhow::Result<()> {
    let game = find_game()?;
    println!("10초 안에 로블록스 창을 클릭하세요. 멈추려면 {}를 누르세요.", config.safety.stop_key);
    let deadline = Instant::now() + Duration::from_secs(10);
    while window::foreground() != game.handle {
        if Instant::now() > deadline {
            bail!("로블록스 창이 앞으로 오지 않아 끝냅니다");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // 창을 클릭한 마우스가 멈출 시간을 준다.
    std::thread::sleep(Duration::from_secs(1));

    let mut input = InputClient::spawn(exe, config.safety.stop_vk()?, config.safety.mouse_stop_px)?;
    input.arm(game.handle)?;
    for key in [Key::W, Key::S] {
        let start = Instant::now();
        let id = input.hold(&[key], 300)?;
        loop {
            input.ping()?;
            match input.wait_event(Duration::from_millis(50)) {
                Some(Event::Done { id: done }) if done == id => break,
                Some(Event::Stopped(reason)) => bail!("멈췄습니다: {}", reason.describe()),
                Some(Event::Rejected { .. }) => bail!("키 입력이 거부됐습니다"),
                _ if start.elapsed() > Duration::from_secs(2) => {
                    bail!("입력 담당이 응답하지 않습니다")
                }
                _ => {}
            }
        }
        println!(
            "{} 300ms: 명령부터 완료까지 {:.1}ms",
            key.name(),
            start.elapsed().as_secs_f64() * 1000.0
        );
    }
    input.disarm()?;
    Ok(())
}

fn name(device: Device) -> &'static str {
    match device {
        Device::Gpu => "GPU(DirectML)",
        Device::Cpu => "CPU",
    }
}
