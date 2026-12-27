//! 게임 화면 위쪽의 가방 막대와 벌집 안내 문구를 읽는다.
//!
//! 좌표는 1920x1080 전체 화면에서 쟀다. 이 표시들은 화면 위쪽 가운데에 붙어 있어 가로 위치를
//! 가운데 기준으로 적는다. 크기가 달라지는 화면에서는 막대를 찾지 못하고 `bag`이 None이 된다.

use std::hash::{DefaultHasher, Hash, Hasher};

use crate::capture::Frame;

/// 화면 가운데 위를 (0, 0)으로 한 사각형.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

const fn region(x0: i32, y0: i32, x1: i32, y1: i32) -> Region {
    Region { x0, y0, x1, y1 }
}

/// 가방 막대와 안내 문구를 모두 담는 범위. 이만큼만 캡처하면 된다.
pub const HUD: Region = region(-240, 0, 420, 130);
/// 표시 화면에 그릴 테두리.
pub const BAG_BOX: Region = region(-4, 17, 298, 61);
pub const HIVE_BOX: Region = region(-184, 57, 400, 125);

const BAG_X: (i32, i32) = (59, 280);
/// 숫자가 없는 막대의 위아래 가장자리.
const BAG_ROWS: [(i32, i32); 2] = [(26, 28), (51, 53)];
/// 막대 위 흰 숫자가 있는 곳.
const BAG_TEXT: Region = region(60, 30, 279, 49);
const BAG_FRAME: Region = region(282, 28, 290, 50);
const E_KEY: Region = region(-175, 64, -157, 118);
const E_BANNER: Region = region(-104, 64, 174, 119);
const R_KEY: Region = region(187, 77, 221, 82);
const R_BANNER: Region = region(230, 76, 390, 108);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hive {
    /// 벌집 앞이 아니다.
    Away,
    /// "Make Honey": 바꿀 꽃가루가 있다.
    Ready,
    /// "Stop Making Honey": 바꾸는 중이다.
    Converting,
    /// "To Make Honey, Collect Pollen": 다 바꿨다.
    Empty,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    /// 가방이 찬 정도(0~1). 막대가 보이지 않으면 None.
    pub bag: Option<f32>,
    /// 가방 숫자의 모양을 줄인 값. 읽은 숫자는 아니지만, 숫자가 바뀌면 이 값도 바뀐다.
    pub bag_text: u64,
    pub hive: Hive,
}

struct Pixels<'a> {
    frame: &'a Frame,
    /// 캡처한 그림에서 화면 가운데 위에 해당하는 위치.
    origin: (i32, i32),
}

impl Pixels<'_> {
    fn at(&self, x: i32, y: i32) -> Option<[i32; 3]> {
        let (x, y) = (x + self.origin.0, y + self.origin.1);
        if x < 0 || y < 0 || x >= self.frame.width as i32 || y >= self.frame.height as i32 {
            return None;
        }
        let i = (y as usize * self.frame.width + x as usize) * 4;
        let p = &self.frame.bgra[i..i + 3];
        Some([p[2] as i32, p[1] as i32, p[0] as i32])
    }

    /// 조건에 맞는 픽셀의 비율. 화면 밖은 맞지 않는 것으로 센다.
    fn share(&self, r: Region, test: impl Fn([i32; 3]) -> bool) -> f32 {
        let hits = (r.y0..r.y1)
            .flat_map(|y| (r.x0..r.x1).map(move |x| (x, y)))
            .filter(|&(x, y)| self.at(x, y).is_some_and(&test))
            .count();
        hits as f32 / ((r.x1 - r.x0) * (r.y1 - r.y0)) as f32
    }
}

fn spread([r, g, b]: [i32; 3]) -> i32 {
    r.max(g).max(b) - r.min(g).min(b)
}

fn is_key(p: [i32; 3]) -> bool {
    p.iter().all(|&c| c >= 220) && spread(p) <= 14
}

fn is_blue([r, _, b]: [i32; 3]) -> bool {
    b - r > 60 && b > 120
}

fn is_red([r, g, b]: [i32; 3]) -> bool {
    r - b > 40 && r - g > 40
}

/// `origin`은 그림 안에서 게임 화면 가운데 위에 해당하는 위치.
pub fn read(frame: &Frame, origin: (i32, i32)) -> Seen {
    let pixels = Pixels { frame, origin };
    Seen { bag: read_bag(&pixels), bag_text: text_shape(&pixels), hive: read_hive(&pixels) }
}

fn read_bag(pixels: &Pixels) -> Option<f32> {
    // 막대 오른쪽의 밝은 테두리가 없으면 막대가 가려졌거나 화면 크기가 다르다.
    let frame = |p: [i32; 3]| p.iter().all(|&c| c > 170) && spread(p) < 60;
    if pixels.share(BAG_FRAME, frame) < 0.8 {
        return None;
    }
    // 찬 부분은 진한 색, 빈 부분은 회색이다. 차오르며 색이 바뀌어도 읽을 수 있게 진하기만 본다.
    let filled = (BAG_X.0..BAG_X.1)
        .take_while(|&x| {
            BAG_ROWS
                .iter()
                .all(|&(y0, y1)| pixels.share(region(x, y0, x + 1, y1), |p| spread(p) > 100) > 0.5)
        })
        .count();
    Some(filled as f32 / (BAG_X.1 - BAG_X.0) as f32)
}

/// 뒤에 비치는 풍경에 흔들리지 않도록 글자 안쪽의 순백색만 본다.
fn text_shape(pixels: &Pixels) -> u64 {
    let mut hasher = DefaultHasher::new();
    for y in BAG_TEXT.y0..BAG_TEXT.y1 {
        for x in BAG_TEXT.x0..BAG_TEXT.x1 {
            pixels.at(x, y).is_some_and(|p| p.iter().all(|&c| c >= 253)).hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn read_hive(pixels: &Pixels) -> Hive {
    // "R View Hive"는 자기 벌집 앞에서만 나온다.
    if pixels.share(R_KEY, is_key) < 0.8 || pixels.share(R_BANNER, is_blue) < 0.6 {
        Hive::Away
    } else if pixels.share(E_KEY, is_key) < 0.8 {
        Hive::Empty
    } else if pixels.share(E_BANNER, is_red) > 0.6 {
        Hive::Converting
    } else {
        Hive::Ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAY: [u8; 3] = [106, 106, 106];
    const LIGHT: [u8; 3] = [230, 230, 230];
    const KEY: [u8; 3] = [238, 238, 242];
    const BLUE: [u8; 3] = [60, 130, 220];
    const RED: [u8; 3] = [200, 60, 60];
    const GREEN: [u8; 3] = [65, 255, 134];

    fn screen(parts: &[(Region, [u8; 3])]) -> Frame {
        let (width, height) = ((HUD.x1 - HUD.x0) as usize, (HUD.y1 - HUD.y0) as usize);
        let mut bgra = [40u8, 90, 40, 255].repeat(width * height);
        for &(r, [red, green, blue]) in parts {
            for y in r.y0..r.y1 {
                for x in r.x0..r.x1 {
                    let i = (y as usize * width + (x - HUD.x0) as usize) * 4;
                    bgra[i..i + 3].copy_from_slice(&[blue, green, red]);
                }
            }
        }
        Frame { width, height, bgra }
    }

    fn see(parts: &[(Region, [u8; 3])]) -> Seen {
        read(&screen(parts), (-HUD.x0, -HUD.y0))
    }

    fn bag(filled: i32, color: [u8; 3]) -> Vec<(Region, [u8; 3])> {
        vec![
            (region(0, 21, 294, 57), LIGHT),
            (region(59, 25, 280, 54), GRAY),
            (region(59, 25, 59 + filled, 54), color),
            // 가운데에 겹치는 흰 숫자
            (region(63, 32, 200, 47), [255, 255, 255]),
        ]
    }

    #[test]
    fn 가방이_찬_정도를_읽는다() {
        for filled in [0, 1, 14, 110, 221] {
            let seen = see(&bag(filled, GREEN)).bag.unwrap();
            assert!((seen - filled as f32 / 221.0).abs() < 0.005, "{filled}: {seen}");
        }
        assert!(see(&bag(200, RED)).bag.unwrap() > 0.9);
    }

    #[test]
    fn 숫자가_바뀐_것을_알아챈다() {
        let with = |width, background| {
            let mut parts = bag(0, GREEN);
            parts[1].1 = background;
            parts[3].0.x1 = width;
            see(&parts).bag_text
        };
        assert_ne!(with(200, GRAY), with(203, GRAY));
        // 뒤 풍경이 바뀌는 것은 상관없다.
        assert_eq!(with(200, GRAY), with(200, [120, 130, 110]));
    }

    #[test]
    fn 막대가_없으면_모른다고_한다() {
        assert_eq!(see(&[]).bag, None);
    }

    #[test]
    fn 벌집_앞의_상태를_구분한다() {
        let r = [(R_KEY, KEY), (R_BANNER, BLUE)];
        let with = |more: &[(Region, [u8; 3])]| see(&[&r[..], more].concat()).hive;
        assert_eq!(see(&[]).hive, Hive::Away);
        assert_eq!(with(&[(E_KEY, KEY), (E_BANNER, BLUE)]), Hive::Ready);
        assert_eq!(with(&[(E_KEY, KEY), (E_BANNER, RED)]), Hive::Converting);
        assert_eq!(with(&[(region(-177, 57, 174, 125), BLUE)]), Hive::Empty);
        // 다른 안내 문구만 있을 때
        assert_eq!(see(&[(E_KEY, KEY), (E_BANNER, BLUE)]).hive, Hive::Away);
    }
}
