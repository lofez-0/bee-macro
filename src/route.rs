//! 이동 경로. 한 줄에 "키 밀리초" 한 단계씩 적은 글이다.
//!
//! ```text
//! w 1200      # 앞으로 1.2초
//! w+a 300     # 왼쪽 앞으로 0.3초
//! wait 500
//! ```

use anyhow::{Context, bail};

use crate::input::engine::MAX_HOLD;
use crate::input::keys::Key;

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// 비어 있으면 기다리기.
    pub keys: Vec<Key>,
    pub ms: u64,
}

impl Step {
    pub fn new(keys: &[Key], ms: u64) -> Self {
        Self { keys: keys.to_vec(), ms }
    }

    pub fn label(&self) -> String {
        if self.keys.is_empty() {
            return "wait".into();
        }
        self.keys.iter().map(|k| k.name()).collect::<Vec<_>>().join("+")
    }

    /// 카메라 기준 이동량. 1은 한 방향으로 1초 걷는 거리, y는 앞쪽이 양수.
    pub fn movement(&self) -> (f32, f32) {
        let has = |k| self.keys.contains(&k) as i32 as f32;
        let (x, y) = (has(Key::D) - has(Key::A), has(Key::W) - has(Key::S));
        let length = x.hypot(y).max(1.0);
        let seconds = self.ms as f32 / 1000.0;
        (x / length * seconds, y / length * seconds)
    }
}

pub fn parse(text: &str) -> anyhow::Result<Vec<Step>> {
    let mut steps = Vec::new();
    for (i, line) in text.lines().enumerate() {
        for part in line.split('#').next().unwrap_or("").split(';') {
            if !part.trim().is_empty() {
                steps.push(parse_step(part).with_context(|| format!("{}번째 줄: {part}", i + 1))?);
            }
        }
    }
    Ok(steps)
}

fn parse_step(text: &str) -> anyhow::Result<Step> {
    let [keys, ms] = text.split_whitespace().collect::<Vec<_>>()[..] else {
        bail!("\"키 밀리초\" 형식이어야 합니다");
    };
    let ms: u64 = ms.parse().context("시간은 밀리초 숫자여야 합니다")?;
    if ms > MAX_HOLD.as_millis() as u64 {
        bail!("한 단계는 {}초를 넘을 수 없습니다", MAX_HOLD.as_secs());
    }
    let keys = match keys {
        "wait" => Vec::new(),
        _ => keys.split('+').map(Key::parse).collect::<Option<_>>().context("모르는 키입니다")?,
    };
    Ok(Step { keys, ms })
}

pub fn format(steps: &[Step]) -> String {
    steps.iter().map(|s| format!("{} {}\n", s.label(), s.ms)).collect()
}

/// 시작점에서 출발해 각 단계가 끝나는 위치.
pub fn points(steps: &[Step]) -> Vec<(f32, f32)> {
    let mut at = (0.0, 0.0);
    let mut out = vec![at];
    for step in steps {
        let (dx, dy) = step.movement();
        at = (at.0 + dx, at.1 + dy);
        out.push(at);
    }
    out
}

/// 가로로 오가며 앞으로 나아갔다가 출발한 자리로 돌아오는 채집 패턴.
pub fn snake(width_ms: u64, gap_ms: u64, rows: u32) -> Vec<Step> {
    let mut steps = Vec::new();
    for (across, back, forward) in [(Key::D, Key::A, Key::W), (Key::D, Key::A, Key::S)] {
        for row in 0..rows {
            let key = if row % 2 == 0 { across } else { back };
            steps.push(Step::new(&[key], width_ms));
            steps.push(Step::new(&[forward], gap_ms));
        }
        if rows % 2 == 1 {
            steps.push(Step::new(&[back], width_ms));
        }
    }
    steps
}

/// 누른 키가 바뀐 시각들을 경로로 바꾼다. `changes`는 (밀리초, 그때부터 눌린 키)이고 마지막은
/// 녹화를 끝낸 시각이다. 앞뒤로 가만히 있던 시간은 뺀다.
pub fn from_changes(changes: &[(u64, Vec<Key>)]) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for pair in changes.windows(2) {
        let mut left = pair[1].0 - pair[0].0;
        if steps.is_empty() && pair[0].1.is_empty() {
            continue;
        }
        let most = MAX_HOLD.as_millis() as u64;
        while left > 0 {
            steps.push(Step { keys: pair[0].1.clone(), ms: left.min(most) });
            left -= left.min(most);
        }
    }
    while steps.last().is_some_and(|s| s.keys.is_empty()) {
        steps.pop();
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 경로를_쓰고_그대로_읽는다() {
        let steps = parse("w 1200 # 앞으로\n\nw+a 300; wait 500\n").unwrap();
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[1], Step::new(&[Key::W, Key::A], 300));
        assert_eq!(parse(&format(&steps)).unwrap(), steps);
    }

    #[test]
    fn 잘못된_경로는_거부한다() {
        for text in ["w", "w 10001", "f4 100", "w abc", "w 1 2"] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn 채집_패턴은_제자리로_돌아온다() {
        for rows in 1..6 {
            let (x, y) = *points(&snake(700, 200, rows)).last().unwrap();
            assert!(x.abs() < 1e-3 && y.abs() < 1e-3, "{rows}줄: {x} {y}");
        }
    }

    #[test]
    fn 녹화한_키를_경로로_바꾼다() {
        let keys = |s: &str| parse(&format!("{s} 1")).unwrap()[0].keys.clone();
        let changes = [
            (0, vec![]),
            (900, keys("w")),
            (13_400, keys("w+d")),
            (13_700, vec![]),
            (14_000, keys("e")),
            (14_100, vec![]),
            (20_000, vec![]),
        ];
        let text = format(&from_changes(&changes));
        assert_eq!(text, "w 10000\nw 2500\nw+d 300\nwait 300\ne 100\n");
        assert!(from_changes(&[(0, vec![]), (500, vec![])]).is_empty());
    }

    #[test]
    fn 대각선은_더_멀리_가지_않는다() {
        let (x, y) = Step::new(&[Key::W, Key::D], 1000).movement();
        assert!((x.hypot(y) - 1.0).abs() < 1e-6);
    }
}
