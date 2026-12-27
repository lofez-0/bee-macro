# bee-macro

벌떼 시뮬레이터(Bee Swarm Simulator)용 오픈소스 매크로입니다. Windows에서 동작합니다.

> **개발 초기 단계입니다.** 아직 채집 기능이 없습니다. 지금은 환경 점검과 키 입력 시험만 됩니다.

## 원칙

- 화면을 보고 키를 누르기만 합니다. 게임 메모리를 읽거나 코드를 주입하지 않습니다.
- 사용 정보를 밖으로 보내지 않습니다.
- 비상 정지는 끌 수 없습니다.

매크로 사용에 따른 계정 제재 위험은 사용자에게 있습니다.

## 사용법

```powershell
.\bee-macro.exe             # 창, 캡처, 추론 속도를 점검하고 설정을 자동으로 고름 (키를 보내지 않음)
.\bee-macro.exe input-test  # 로블록스에서 앞뒤로 0.3초씩 움직여 봄
```

### 멈추는 조건

다음 중 하나라도 일어나면 누른 키를 모두 떼고 멈춥니다.

- 정지 키(기본 F8)를 누름
- 마우스를 40픽셀 넘게 움직임
- 로블록스가 아닌 창이 앞으로 옴
- 본체가 0.3초 넘게 응답하지 않거나 꺼짐

### 설정

GPU와 CPU 속도를 재서 추론 장치, 인식 크기, 인식 횟수를 자동으로 고릅니다. 직접 정하려면
[bee-macro.example.toml](bee-macro.example.toml)을 `bee-macro.toml`로 바꿔 exe 옆에 두세요.

## 구조

exe는 하나지만 두 프로세스로 돕니다.

| 프로세스 | 하는 일 |
|---|---|
| 본체 | 창 찾기, 캡처(DXGI), 추론(ONNX Runtime + DirectML), 판단 |
| 입력 담당 | 정해진 시간만큼 키 누르기, 비상 정지 |

나눈 이유는 추론 때문에 키 입력 시간이 흔들리지 않게 하고, 본체가 죽어도 키를 떼기 위해서입니다.

## 개발

Rust 1.92 이상과 Visual Studio C++ 빌드 도구가 필요합니다.

```powershell
cargo test
cargo test --test input_worker -- --ignored --test-threads=1  # 실제로 왼쪽 Shift를 눌러 봄
cargo build --release
```

`assets/bench_*.onnx`는 속도만 재는 가짜 신경망이며 `tools/make_bench_model.py`로 만듭니다.

## 라이선스

[MIT](LICENSE)
