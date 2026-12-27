//! 설정 파일. 적지 않은 항목은 자동으로 정한다.

use std::path::Path;

use anyhow::{Context, bail};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Auto,
    Accurate,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Device {
    Gpu,
    Cpu,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub performance: Performance,
    pub safety: Safety,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Performance {
    pub mode: Mode,
    /// 없으면 자동.
    pub device: Option<Device>,
    pub gpu_index: i32,
    /// 없으면 자동.
    pub input_size: Option<u32>,
    pub max_hz: u32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Safety {
    pub stop_key: String,
    pub mouse_stop_px: i32,
}

impl Default for Performance {
    fn default() -> Self {
        Self { mode: Mode::Auto, device: None, gpu_index: 0, input_size: None, max_hz: 30 }
    }
}

impl Default for Safety {
    fn default() -> Self {
        Self { stop_key: "F8".into(), mouse_stop_px: 40 }
    }
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read_to_string(path) {
            // 메모장이 붙이는 BOM을 뗀다.
            Ok(text) => Self::parse(text.trim_start_matches('\u{feff}'))
                .with_context(|| format!("{} 설정이 잘못됐습니다", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("{}을 읽지 못했습니다", path.display())),
        }
    }

    fn parse(text: &str) -> anyhow::Result<Self> {
        let config: Self = toml::from_str(text)?;
        let p = &config.performance;
        if p.input_size.is_some_and(|s| !crate::infer::SIZES.contains(&s)) {
            bail!("input_size는 {:?} 중 하나여야 합니다", crate::infer::SIZES);
        }
        if !(1..=60).contains(&p.max_hz) {
            bail!("max_hz는 1~60이어야 합니다");
        }
        if p.gpu_index < 0 {
            bail!("gpu_index는 0 이상이어야 합니다");
        }
        // 마우스 감지를 사실상 끄는 값은 받지 않는다.
        if !(5..=200).contains(&config.safety.mouse_stop_px) {
            bail!("mouse_stop_px는 5~200이어야 합니다");
        }
        config.safety.stop_vk()?;
        Ok(config)
    }
}

impl Safety {
    /// 정지 키의 가상 키 코드. 게임이 쓰지 않는 F1~F12만 받는다.
    pub fn stop_vk(&self) -> anyhow::Result<i32> {
        self.stop_key
            .strip_prefix(['F', 'f'])
            .and_then(|n| n.parse::<i32>().ok())
            .filter(|n| (1..=12).contains(n))
            .map(|n| 0x6F + n)
            .context("stop_key는 F1~F12 중 하나여야 합니다")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 빈_설정은_기본값이다() {
        assert_eq!(Config::parse("").unwrap(), Config::default());
        assert_eq!(Config::default().safety.stop_vk().unwrap(), 0x77);
    }

    #[test]
    fn 예시_설정은_기본값과_같다() {
        let text = include_str!("../bee-macro.example.toml");
        assert_eq!(Config::parse(text).unwrap(), Config::default());
    }

    #[test]
    fn 직접_고정할_수_있다() {
        let c = Config::parse("[performance]\ndevice = \"cpu\"\ninput_size = 416").unwrap();
        assert_eq!(c.performance.device, Some(Device::Cpu));
        assert_eq!(c.performance.input_size, Some(416));
    }

    #[test]
    fn 잘못된_값은_거부한다() {
        for text in [
            "[performance]\ninput_size = 500",
            "[performance]\nmax_hz = 0",
            "[performance]\ngpu_index = -1",
            "[performance]\ndevise = \"cpu\"",
            "[safety]\nmouse_stop_px = 99999",
            "[safety]\nstop_key = \"W\"",
            "[safety]\nstop_key = \"F13\"",
        ] {
            assert!(Config::parse(text).is_err(), "{text}");
        }
    }
}
