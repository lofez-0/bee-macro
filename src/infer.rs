//! ONNX Runtime 연결과 속도 측정.

use std::time::{Duration, Instant};

use anyhow::anyhow;
use ort::environment::Environment;
use ort::ep;
use ort::session::Session;
use ort::value::TensorRef;

use crate::config::Device;
use crate::perf::Measurement;

pub const SIZES: [u32; 2] = [640, 416];

const WARMUP: usize = 5;
const MAX_RUNS: usize = 60;
const MAX_TIME: Duration = Duration::from_millis(1200);

/// 속도만 재는 신경망. tools/make_bench_model.py가 만든다.
fn bench_model(size: u32) -> &'static [u8] {
    match size {
        640 => include_bytes!("../assets/bench_640.onnx"),
        416 => include_bytes!("../assets/bench_416.onnx"),
        _ => unreachable!("SIZES에 없는 크기: {size}"),
    }
}

pub struct Runtime(Environment);

impl Runtime {
    pub fn new() -> anyhow::Result<Self> {
        // 사용 정보를 밖으로 보내지 않는다.
        let environment = ort::init().with_telemetry(false).build();
        Ok(Self(environment.map_err(|e| anyhow!("{e}"))?))
    }
}

pub fn open(
    runtime: &Runtime,
    model: &[u8],
    device: Device,
    gpu_index: i32,
) -> anyhow::Result<Session> {
    let provider = match device {
        Device::Gpu => ep::DirectML::default().with_device_id(gpu_index).build(),
        Device::Cpu => ep::CPU::default().build(),
    };
    // error_on_failure가 없으면 DirectML 실패 시 조용히 CPU로 바뀌어 측정이 틀어진다.
    let builder = Session::builder(&runtime.0).map_err(|e| anyhow!("{e}"))?;
    let mut builder = builder
        .with_execution_providers([provider.error_on_failure()])
        .map_err(|e| anyhow!("{e}"))?
        // DirectML은 메모리 패턴과 병렬 실행을 지원하지 않는다.
        .with_memory_pattern(false)
        .map_err(|e| anyhow!("{e}"))?
        .with_parallel_execution(false)
        .map_err(|e| anyhow!("{e}"))?;
    builder.commit_from_memory(model).map_err(|e| anyhow!("{e}"))
}

pub fn measure(
    runtime: &Runtime,
    device: Device,
    size: u32,
    gpu_index: i32,
) -> anyhow::Result<Measurement> {
    let mut session = open(runtime, bench_model(size), device, gpu_index)?;
    let side = size as usize;
    let input = vec![0.5f32; 3 * side * side];
    let mut run = || -> anyhow::Result<f64> {
        let start = Instant::now();
        let tensor = TensorRef::from_array_view(([1usize, 3, side, side], input.as_slice()))
            .map_err(|e| anyhow!("{e}"))?;
        let outputs = session.run(ort::inputs![tensor]).map_err(|e| anyhow!("{e}"))?;
        // 결과를 CPU에서 읽을 수 있을 때까지가 실제로 걸리는 시간이다.
        outputs[0].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
        Ok(start.elapsed().as_secs_f64() * 1000.0)
    };
    for _ in 0..WARMUP {
        run()?;
    }
    let mut times = Vec::with_capacity(MAX_RUNS);
    let start = Instant::now();
    while times.len() < MAX_RUNS && (times.len() < 5 || start.elapsed() < MAX_TIME) {
        times.push(run()?);
    }
    times.sort_by(f64::total_cmp);
    let at = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize];
    Ok(Measurement { device, size, median_ms: at(0.5), p95_ms: at(0.95) })
}
