//! 측정한 속도로 추론 장치, 인식 크기, 인식 횟수를 고른다.

use crate::config::{Device, Mode, Performance};

/// 추론이 이 시간 안에 끝나야 그 크기를 "충분히 빠르다"고 본다.
const BUDGET_MS: f64 = 33.0;
/// CPU는 게임과 자원을 나눠 쓰므로 이만큼 확실히 빠를 때만 GPU 대신 고른다.
const CPU_ADVANTAGE: f64 = 0.8;
/// 캡처와 판단에 남겨 둘 여유.
const HEADROOM: f64 = 1.5;
const MIN_HZ: u32 = 5;
const LIGHT_MAX_HZ: u32 = 15;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measurement {
    pub device: Device,
    pub size: u32,
    pub median_ms: f64,
    pub p95_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Choice {
    pub device: Device,
    pub size: u32,
    pub hz: u32,
    pub p95_ms: f64,
}

/// 설정상 재 볼 필요가 있는 조합.
pub fn candidates(config: &Performance, sizes: &[u32]) -> Vec<(Device, u32)> {
    let sizes: Vec<u32> = match (config.input_size, config.mode) {
        (Some(size), _) => vec![size],
        (None, Mode::Auto) => sizes.to_vec(),
        (None, Mode::Accurate) => sizes.iter().max().copied().into_iter().collect(),
        (None, Mode::Light) => sizes.iter().min().copied().into_iter().collect(),
    };
    let devices = match config.device {
        Some(device) => vec![device],
        None => vec![Device::Gpu, Device::Cpu],
    };
    sizes.iter().flat_map(|&s| devices.iter().map(move |&d| (d, s))).collect()
}

/// 측정에 실패한 조합은 `measured`에 없어야 한다. 쓸 수 있는 것이 없으면 None.
pub fn choose(config: &Performance, measured: &[Measurement]) -> Option<Choice> {
    let mut sizes: Vec<u32> = measured.iter().map(|m| m.size).collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    sizes.dedup();

    let best: Vec<Measurement> = sizes.iter().filter_map(|&s| best_device(measured, s)).collect();
    // 큰 크기부터 보고, 모두 느리면 가장 작은 크기를 쓴다.
    let pick = best.iter().find(|m| m.p95_ms <= BUDGET_MS).or(best.last())?;

    let cap = match config.mode {
        Mode::Light => config.max_hz.min(LIGHT_MAX_HZ),
        _ => config.max_hz,
    };
    let hz = ((1000.0 / (pick.p95_ms * HEADROOM)) as u32).max(MIN_HZ).min(cap);
    Some(Choice { device: pick.device, size: pick.size, hz, p95_ms: pick.p95_ms })
}

fn best_device(measured: &[Measurement], size: u32) -> Option<Measurement> {
    let find = |d| measured.iter().find(|m| m.size == size && m.device == d).copied();
    match (find(Device::Gpu), find(Device::Cpu)) {
        (Some(gpu), Some(cpu)) if cpu.p95_ms < gpu.p95_ms * CPU_ADVANTAGE => Some(cpu),
        (Some(gpu), _) => Some(gpu),
        (None, cpu) => cpu,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Device::{Cpu, Gpu};

    fn m(device: Device, size: u32, p95_ms: f64) -> Measurement {
        Measurement { device, size, median_ms: p95_ms, p95_ms }
    }

    fn pick(config: &Performance, measured: &[Measurement]) -> (Device, u32, u32) {
        let c = choose(config, measured).unwrap();
        (c.device, c.size, c.hz)
    }

    #[test]
    fn 빠르면_큰_크기와_gpu를_고른다() {
        let all = [m(Gpu, 640, 22.0), m(Cpu, 640, 28.0), m(Gpu, 416, 12.0), m(Cpu, 416, 12.0)];
        assert_eq!(pick(&Performance::default(), &all), (Gpu, 640, 30));
    }

    #[test]
    fn cpu는_확실히_빠를_때만_고른다() {
        let auto = Performance::default();
        assert_eq!(pick(&auto, &[m(Gpu, 640, 20.0), m(Cpu, 640, 17.0)]).0, Gpu);
        assert_eq!(pick(&auto, &[m(Gpu, 640, 20.0), m(Cpu, 640, 15.0)]).0, Cpu);
    }

    #[test]
    fn gpu를_못_쓰면_cpu로_간다() {
        assert_eq!(pick(&Performance::default(), &[m(Cpu, 640, 25.0)]), (Cpu, 640, 26));
        assert_eq!(choose(&Performance::default(), &[]), None);
    }

    #[test]
    fn 느리면_크기를_줄이고_그래도_느리면_횟수를_줄인다() {
        let auto = Performance::default();
        assert_eq!(pick(&auto, &[m(Gpu, 640, 40.0), m(Gpu, 416, 20.0)]), (Gpu, 416, 30));
        assert_eq!(pick(&auto, &[m(Gpu, 640, 200.0), m(Gpu, 416, 80.0)]), (Gpu, 416, 8));
        assert_eq!(pick(&auto, &[m(Cpu, 416, 900.0)]), (Cpu, 416, 5));
    }

    #[test]
    fn 설정에_따라_잴_조합이_달라진다() {
        let sizes = [640, 416];
        let auto = Performance::default();
        assert_eq!(candidates(&auto, &sizes).len(), 4);
        let accurate = Performance { mode: Mode::Accurate, ..auto.clone() };
        assert_eq!(candidates(&accurate, &sizes), [(Gpu, 640), (Cpu, 640)]);
        let light = Performance { mode: Mode::Light, ..auto.clone() };
        assert_eq!(candidates(&light, &sizes), [(Gpu, 416), (Cpu, 416)]);
        let fixed = Performance { device: Some(Cpu), input_size: Some(640), ..light };
        assert_eq!(candidates(&fixed, &sizes), [(Cpu, 640)]);
    }

    #[test]
    fn 가볍게_모드와_상한은_횟수를_제한한다() {
        let light = Performance { mode: Mode::Light, ..Default::default() };
        assert_eq!(pick(&light, &[m(Gpu, 416, 5.0)]).2, 15);
        let capped = Performance { max_hz: 3, ..Default::default() };
        assert_eq!(pick(&capped, &[m(Gpu, 640, 5.0)]).2, 3);
    }
}
