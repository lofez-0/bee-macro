//! DXGI 화면 복제로 원하는 영역만 가져온다.

use anyhow::{Context, anyhow, bail};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
};
use windows::core::Interface;

use crate::window::Area;

pub struct Frame {
    pub width: usize,
    pub height: usize,
    /// 한 픽셀이 B, G, R, A 네 바이트.
    pub bgra: Vec<u8>,
}

impl Frame {
    /// 인식 문제를 살펴볼 때 쓰는 32비트 BMP 저장.
    pub fn save_bmp(&self, path: &std::path::Path) -> std::io::Result<()> {
        let size = 54 + self.bgra.len() as u32;
        let mut out = Vec::with_capacity(size as usize);
        out.extend(b"BM");
        out.extend([size, 0, 54, 40, self.width as u32].map(u32::to_le_bytes).concat());
        // 높이가 음수면 위에서부터 저장한다.
        out.extend((-(self.height as i32)).to_le_bytes());
        out.extend([1u16, 32].map(u16::to_le_bytes).concat());
        out.extend([0u32; 6].map(u32::to_le_bytes).concat());
        out.extend(&self.bgra);
        std::fs::write(path, out)
    }
}

pub enum Grab {
    New(Frame),
    /// 기다리는 동안 화면이 바뀌지 않았다.
    Unchanged,
    /// 해상도 변경, 전체 화면 전환 등으로 끊겼다. Capture를 새로 만들어야 한다.
    Lost,
}

pub struct Capture {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    staging: Option<(ID3D11Texture2D, i32, i32)>,
    screen: Area,
}

impl Capture {
    /// `area`가 가장 많이 걸친 모니터를 고른다.
    pub fn new(area: &Area) -> anyhow::Result<Self> {
        let (adapter, output, screen) = pick_output(area)?;
        let mut device = None;
        let mut context = None;
        // SAFETY: 출력 인자는 이 함수의 지역 변수다.
        unsafe {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .context("Direct3D 11 장치를 만들지 못했습니다")?;
        }
        let device = device.context("Direct3D 11 장치가 비어 있습니다")?;
        let context = context.context("Direct3D 11 컨텍스트가 비어 있습니다")?;
        // SAFETY: 같은 어댑터로 만든 장치를 넘긴다.
        let duplication = unsafe { output.DuplicateOutput(&device) }
            .context("화면 복제를 시작하지 못했습니다")?;
        Ok(Self { device, context, duplication, staging: None, screen })
    }

    pub fn screen(&self) -> Area {
        self.screen
    }

    pub fn grab(&mut self, area: &Area, timeout_ms: u32) -> anyhow::Result<Grab> {
        let Some(area) = self.screen.intersect(area) else {
            bail!("창이 캡처 중인 모니터 밖에 있습니다");
        };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        // SAFETY: 출력 인자는 지역 변수이고, 성공했을 때만 ReleaseFrame을 부른다.
        unsafe {
            match self.duplication.AcquireNextFrame(timeout_ms, &mut info, &mut resource) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(Grab::Unchanged),
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => return Ok(Grab::Lost),
                Err(e) => return Err(e).context("화면을 가져오지 못했습니다"),
            }
            // 0이면 마우스 포인터만 움직였거나, 시작 직후라 아직 검은 화면이다.
            let changed = info.LastPresentTime != 0;
            let result = if changed {
                self.copy(resource, &area).map(Grab::New)
            } else {
                Ok(Grab::Unchanged)
            };
            let _ = self.duplication.ReleaseFrame();
            result
        }
    }

    /// SAFETY: AcquireNextFrame과 ReleaseFrame 사이에서만 부른다.
    unsafe fn copy(
        &mut self,
        resource: Option<IDXGIResource>,
        area: &Area,
    ) -> anyhow::Result<Frame> {
        let (width, height) = (area.width(), area.height());
        let staging = self.staging(width, height)?;
        let texture: ID3D11Texture2D = resource.context("빈 화면을 받았습니다")?.cast()?;
        let region = D3D11_BOX {
            left: (area.left - self.screen.left) as u32,
            top: (area.top - self.screen.top) as u32,
            front: 0,
            right: (area.right - self.screen.left) as u32,
            bottom: (area.bottom - self.screen.top) as u32,
            back: 1,
        };
        let (width, height) = (width as usize, height as usize);
        let mut bgra = Vec::with_capacity(width * height * 4);
        // SAFETY: region은 화면 안으로 잘려 있고, 읽기는 Map과 Unmap 사이에서 행 단위로만 한다.
        unsafe {
            self.context.CopySubresourceRegion(&staging, 0, 0, 0, 0, &texture, 0, Some(&region));
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for y in 0..height {
                let row = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                bgra.extend_from_slice(std::slice::from_raw_parts(row, width * 4));
            }
            self.context.Unmap(&staging, 0);
        }
        Ok(Frame { width, height, bgra })
    }

    fn staging(&mut self, width: i32, height: i32) -> anyhow::Result<ID3D11Texture2D> {
        if let Some((texture, w, h)) = &self.staging
            && (*w, *h) == (width, height)
        {
            return Ok(texture.clone());
        }
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: width as u32,
            Height: height as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        desc.SampleDesc.Count = 1;
        let mut texture = None;
        // SAFETY: 출력 인자는 지역 변수다.
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture))? };
        let texture = texture.context("화면을 담을 텍스처가 비어 있습니다")?;
        self.staging = Some((texture.clone(), width, height));
        Ok(texture)
    }
}

fn pick_output(area: &Area) -> anyhow::Result<(IDXGIAdapter1, IDXGIOutput1, Area)> {
    let mut best: Option<(i64, IDXGIAdapter1, IDXGIOutput1, Area)> = None;
    // SAFETY: 열거와 조회만 한다.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        for a in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(a) else { break };
            for o in 0.. {
                let Ok(output) = adapter.EnumOutputs(o) else { break };
                let r = output.GetDesc()?.DesktopCoordinates;
                let screen = Area { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
                let Some(shared) = screen.intersect(area) else { continue };
                let pixels = shared.width() as i64 * shared.height() as i64;
                if best.as_ref().is_none_or(|b| pixels > b.0) {
                    best = Some((pixels, adapter.clone(), output.cast()?, screen));
                }
            }
        }
    }
    best.map(|(_, a, o, s)| (a, o, s)).ok_or_else(|| anyhow!("창이 있는 모니터를 찾지 못했습니다"))
}
