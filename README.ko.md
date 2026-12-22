# 숫돌(sutdol) · Claude Code와 Codex CLI를 위한 A/B 테스트 기반 메모리

[![합성 예시 두 건 모두 교훈을 보여주자 20세션 중 실수가 반복된 세션이 10개에서 2개로 줄었습니다. 사용자 개입은 win에서 1개로 유지됐고 guard에서 9개로 늘었습니다.](docs/assets/demo.ko.svg)](#결과-읽는-법)

[![CI](https://github.com/tak-bro/sutdol/actions/workflows/ci.yml/badge.svg)](https://github.com/tak-bro/sutdol/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](Cargo.toml)
[English](README.md)

**두 예시 모두 같은 실수가 반복된 세션은 20개 중 10개에서 2개로 줄었습니다.** 하지만 두 번째 예시에서는 사용자가 개입한 세션이 1개에서 9개로 늘었습니다.

숫돌은 코딩 에이전트의 세션 기록에서 반복되는 실수를 찾습니다. 같은 상황이 다시 오면 일부 세션에만 짧은 교훈을 보여줍니다.
그런 다음 두 그룹에서 실수가 얼마나 자주 반복됐는지, 사용자가 개입한 세션의 비율은 어땠는지 비교합니다.

[빠른 시작](#빠른-시작) · [작동 원리](#작동-원리) · [개인정보](#어떤-데이터가-외부로-나가나요) · [명령어](#명령어) · [자주 묻는 질문](#자주-묻는-질문)

## 빠른 시작

macOS나 Linux에서 Rust 1.89 이상으로 설치합니다. 설치 후 UTC 기준 어제까지 7일간의 세션을 살펴보세요.

```sh
cargo install --git https://github.com/tak-bro/sutdol --locked sutdol
sutdol scan --days 7
```

바이너리로 설치하려면 [릴리스 목록](https://github.com/tak-bro/sutdol/releases)에서 `scan`을 지원하는 버전을 확인하세요.
다운로드한 파일은 `gh attestation verify <archive.tar.gz> --repo tak-bro/sutdol`로 검증할 수 있습니다.

`scan`은 이 컴퓨터에 있는 Claude Code, Codex CLI, pi의 세션 기록을 읽습니다.
모델이나 훅을 설정할 필요가 없고, 분석 결과를 디스크에 저장하지 않습니다.
아래는 [세 에이전트를 함께 검사하는 테스트](crates/cli/tests/scan.rs)의 출력 예시입니다.

```text
  ·····●●  Stale edit · 3 sessions · 2 days · 4 events
    Re-read the changed file and reconcile concurrent edits before retrying a write.
```

에이전트가 파일을 읽은 뒤 내용이 바뀌어 세션 3개에서 총 4번 수정에 실패했습니다.
왼쪽부터 하루씩 읽으면 마지막 이틀에만 오류가 났습니다. 숫돌은 다시 쓰기 전에 파일을 읽고 그사이 바뀐 내용을 반영하라고 제안합니다.

**아직 세션 기록이 없다면** `sutdol demo`로 합성 데이터에 실제 판정 기준을 적용해 볼 수 있습니다.
저장소를 복제했다면 `cargo run --locked -- demo`로 실행하거나 `cargo install --locked --path crates/cli`로 설치하세요.

### 별도 모델 없이 교훈 시험하기

```sh
sutdol local          # 반복되는 실패를 찾아 교훈별 시험 시작
sutdol local init     # 복사할 훅 설정과 예약 작업 출력
```

1. 기존 훅을 유지한 채 필요한 설정을 `~/.claude/settings.json` 또는 `~/.codex/hooks.json`에 추가합니다.
   Codex에서는 `/hooks`에서 새 훅을 신뢰하도록 설정합니다.
2. 출력된 예약 작업을 macOS에서는 launchd에, Linux에서는 cron에 등록합니다.
   매일 정오에 `sutdol local run`이 실행됩니다. 직접 실행할 때도 같은 명령을 씁니다.
3. 평소처럼 에이전트를 사용합니다. 다음 예약 작업이 끝나면 `sutdol local impact`로 교훈별 재발률과 사용자 교정률,
   판정까지 더 필요한 세션 수를 확인합니다.

예를 들어 서로 다른 두 세션에서 `Edit`으로 파일을 수정하다가 위와 같은 오류가 나면 시험을 시작합니다.
이후 `Edit` 호출 때 파일을 다시 읽으라는 교훈이 나올 수 있습니다. `Read`를 호출할 때는 이 교훈이 나오지 않습니다.
`scan`은 여러 도구의 오류를 합쳐 집계하므로 보고서에 뜬 제안도 도구별 근거가 부족하면 시험을 기다립니다.

### 학습 방식 선택하기

에이전트 하나에는 숫돌 훅을 한 방식으로만 설정하세요. 두 방식을 함께 쓰면 교훈이 중복되거나 비교 결과가 달라질 수 있습니다.

| | 내장 교훈으로 로컬 학습 | 모델로 맞춤 교훈 작성 |
|---|---|---|
| 매일 실행할 명령 | `sutdol local run` | `sutdol run` |
| 학습 근거 | 도구나 셸 프로그램별로 반복된 알려진 오류 | 도구 호출 실패와 사용자의 교정 |
| 교훈 문구 | 오류 유형에 맞는 내장 문구 선택 | 프로젝트·스킬·도구에 맞춰 모델이 작성 |
| 효과가 확인되면 | 훅이 계속 보여줍니다 | 프로젝트 메모리, 스킬, 전역 규칙에 반영할 수 있습니다 |
| 결과 조회 | `sutdol local impact` | `sutdol impact` |

### 모델로 맞춤 교훈 만들기

기본 설정은 Claude CLI로 Haiku를 호출합니다. 다른 명령을 쓰려면 `IMPROVE_MODEL_CMD`를 지정하세요.
Codex만 사용한다면 셸과 예약 작업에 모두 `SUTDOL_SOURCES=codex`를 설정합니다.

**실행 전에 [교훈이 반영되는 곳](#교훈이-반영되는-곳)을 확인하세요.**
이 모드는 프로젝트 메모리를 직접 수정할 수 있습니다. 저장소를 연결하면 이슈를 열거나 스킬 PR을 자동으로 머지할 수도 있습니다.

```sh
sutdol init      # 모델 학습용 훅 설정과 예약 작업 출력
sutdol doctor    # 설정을 복사한 뒤 실행 환경 점검
sutdol run       # 세션 수집, 교훈 작성, 효과 판정
sutdol status    # 수집한 근거와 시험 중인 교훈 확인
sutdol impact    # 교훈을 본 그룹과 보지 않은 그룹 비교
```

두 모드 모두 `init`은 설정을 화면에만 출력합니다. 예약 작업에는 현재 셸의 `PATH`가 들어갑니다.
그 밖에 변경한 환경 변수는 필요한 훅과 예약 작업에도 직접 지정하세요.

## 작동 원리

![반복된 실수에서 교훈을 만들고 일부 세션에만 보여준 뒤 두 그룹의 재발률을 비교하는 과정](docs/assets/how-it-works.png)

숫돌은 교훈마다 별도의 실험을 진행합니다. 같은 세션은 같은 교훈에 대해 항상 같은 그룹에 속합니다.
기본 설정에서는 세션의 30%가 교훈을 보지 않는 대조군입니다.
두 그룹 모두 교훈을 처음 보여줄 수 있었던 시점을 기록합니다.

훅은 한 번에 최대 3개, 총 600자까지 교훈을 전달합니다. 세션당 최대 12개이며 같은 교훈은 한 번만 나옵니다.
한 도구에 후보가 많으면 세션마다 순서를 바꿔 뒤에 있는 교훈도 시험합니다.

![세션 A에는 교훈을 보여주고 대조군인 세션 B에는 보여주지 않는 훅 실행 화면](docs/assets/demo.gif)

녹화에는 `gh pr create`에 관해 미리 작성한 교훈을 사용했습니다.
세션 B의 화면에는 아무것도 나오지 않지만, 대조군 기록은 비교에 쓰입니다.

### 결과 읽는 법

판정 단위는 세션입니다. 수집이 끝난 날짜의 기록에서 교훈을 처음 보여주거나 숨긴 뒤에
같은 실수가 다시 나왔는지, 사용자가 개입했는지 확인합니다. 한 세션에서 같은 실수로 열 번 재시도해도 재발한 세션은 하나입니다.

아래는 `sutdol demo`의 서로 독립적인 합성 예시입니다. 각 칸에서 왼쪽은 교훈을 본 그룹, 오른쪽은 대조군입니다.

| 판정 | 실수 재발 | 사용자 교정 | 의미 |
|---|---|---|---|
| `wait` | 1/10 vs 10/20 | 1/10 vs 1/20 | 한쪽이라도 세션이 15개 미만입니다 |
| `open` | 15/40 vs 16/40 | 1/40 vs 1/40 | 아직 차이가 뚜렷하지 않습니다 |
| `win` | 3/40 vs 16/40 | 1/40 vs 1/40 | 실수가 줄었습니다 |
| `guard` | 3/40 vs 16/40 | 9/40 vs 1/40 | 실수는 줄었지만 사람이 더 자주 개입해야 했습니다 |
| `loss` | 16/40 vs 3/40 | 1/40 vs 1/40 | 실수가 늘었습니다 |
| `flat` | 14/280 vs 6/120 | 9/280 vs 4/120 | 400세션 안에 이기지 못했습니다 |

매일 다시 판정하므로, 반복해서 확인해도 유효한 순차 검정을 씁니다(기준 p < 0.1). 시뮬레이션에서 효과가 없는 교훈이 이긴 비율은 5% 미만이었습니다. 재발률이 낮아져도 사용자 교정률이 높아지면 승격을 보류합니다.
`win`이 두 번 연속 기록되면 교훈의 상태가 `winner`가 됩니다. `loss`가 두 번 연속 기록되면 교훈을 폐기합니다.
400세션 안에 이기지 못한 교훈도 폐기해 다른 교훈에 자리를 내줍니다.
집계와 판정이 같으면 다시 세지 않습니다. 로컬 모드에서는 오래된 기록이 만료돼 표본 수만 줄어든 경우에도 두 번째 승패로 인정하지 않습니다.

두 `impact` 명령은 저장된 상태와 현재 남아 있는 기록에 따른 비교 결과를 함께 보여줍니다.
조회만으로 상태가 바뀌지는 않습니다. 가령 `active`인 교훈에서 현재 표본이 `win`이라면 두 번째 승리를 기다리는 중일 수 있습니다.

### 교훈이 반영되는 곳

로컬 모드에서 효과가 확인된 교훈은 훅에 남습니다. 이 모드는 모델을 호출하거나 프로젝트를 수정하지 않으며 PR이나 알림도 보내지 않습니다.

모델 모드에서는 `retain`이 근거를 추출하고 `consolidate`가 교훈으로 묶은 뒤 `judge`가 효과를 판정합니다.
반영을 기다리던 교훈이 `win` 이외의 판정을 받으면 두 번 연속 이길 때까지 반영을 보류합니다.
시험을 시작한 뒤 모델이 교훈을 고치면 새 버전은 근거만 이어받고 시험을 처음부터 시작합니다. 기존 결과는 이전 버전에 남습니다.

| 적용 범위 | 모델 모드의 동작 | 되돌리는 방법 |
|---|---|---|
| `project:` | 프로젝트의 `MEMORY.md`에서 `## Learned` 아래에 추가 | `<!-- obs:<id> -->`가 붙은 줄을 삭제합니다. 이미 반영한 ID는 다시 쓰지 않습니다. |
| `skill:` | `SKILL.md` 변경 PR을 열고 로컬 CI 통과 후 `gh pr merge --squash --admin` 시도 | 머지된 변경을 되돌립니다. |
| `tool:`, `bash:`, `hook:` | `claude/rules/learned.md`를 수정하는 초안 PR 생성 | PR을 닫아 거절하거나 머지된 변경을 되돌립니다. |

스킬과 전역 규칙의 PR을 만들려면 `IMPROVE_REPO` 또는 `AGENT_CONFIG`에 저장소 경로를 지정하고 GitHub CLI에 로그인해야 합니다.
`SUTDOL_MEMORY=0`은 프로젝트 메모리와 전역 규칙 반영만 끕니다. 스킬 PR과 이슈 생성은 계속 사용할 수 있습니다.

모델 모드는 새 스킬도 제안합니다. 이틀 이상에 걸쳐 세션 3개 이상에서 같은 세 단계가 연달아 나오면 후보로 검토합니다.
슬래시 명령이나 스킬로 이미 실행한 작업은 제외합니다.
세 단계를 모두 언급한 스킬이 없으면 `LEARN_ISSUE_CMD`에 `--no-merge`를 붙여 후보를 이슈로 등록할 수 있습니다.
`consolidate`를 한 번 실행할 때 새 후보는 최대 하나만 만들며, 훅에서는 보여주지 않습니다.

## 명령어

| 명령 | 동작 |
|---|---|
| `sutdol scan` | 반복 오류를 세션 수 순으로 정렬하고 사용자 교정을 직전 행동별로 집계 |
| `sutdol scan --details` | 여러 세션에 걸쳐 반복된 오류 문구를 정규화해 표시. 공유 전 민감한 내용 확인 |
| `sutdol scan --rules` | `AGENTS.md`나 `CLAUDE.md`용 마크다운 초안 출력. A/B 검증 전이므로 검토 필요 |
| `sutdol demo` | 합성 데이터로 다섯 가지 판정 재현 |
| `sutdol local` 또는 `sutdol local run` | 로컬 근거 수집, 내장 교훈 판정, 훅이 읽는 목록 갱신 |
| `sutdol local init` 또는 `sutdol init` | 선택한 방식에 맞는 설정 안내 출력 |
| `sutdol local hook` 또는 `sutdol hook` | 표준 입력으로 에이전트의 JSON을 읽고 교훈 전달. Codex는 `--codex` 추가 |
| `sutdol local impact` 또는 `sutdol impact` | 교훈별 A/B 결과 조회 |
| `sutdol doctor` | 모델 모드 실행 환경 점검. 필수 항목에 문제가 있으면 종료 코드 1 |
| `sutdol run` | 모델 학습 세 단계 실행. 중간에 실패해도 다음 단계로 넘어가므로 종료 코드가 0이어도 표준 오류 확인 |
| `sutdol run --strict` | 같은 실행이지만 단계가 실패했거나, 모델 호출이 답을 못 받았거나, 트랜스크립트를 읽지 못했으면 종료 코드 1. `partial:` 줄이 단계별 결과를 알려 줌 |
| `sutdol retain [--rebuild]` | 이벤트와 근거 수집. `--rebuild`는 일일 추출 한도 안에서 수집을 마친 날짜도 다시 처리 |
| `sutdol consolidate` | 교훈과 `recall.json` 갱신 |
| `sutdol judge` | 판정 기록, 교훈 반영, 진행 중인 PR 확인, 이슈 등록 |
| `sutdol status` | 모델 모드 집계와 시험 중이거나 이긴 항목 최대 20개 표시 |

`--days N`과 `--today YYYY-MM-DD`로 조회 기간을 정합니다. UTC 기준 지정일 직전까지 N일을 처리합니다.
`scan`과 `local run`의 기본값은 14일이고 1~365일을 지정할 수 있습니다. 날짜별 표시는 31일 이하일 때만 나옵니다.
`run`과 `retain`의 기본값은 3일입니다.

`sutdol --help`는 명령마다 하는 일과 쓰기 여부를 알려 줍니다. 실패한 명령은 표준 오류 끝에 `fix:` 줄과 `retry:` 줄을
남깁니다. sutdol을 부르는 에이전트가 기대할 수 있는 동작은 [에이전트 계약](docs/agent-contract.md)에 있습니다.

## 환경 변수

| 변수 | 기본값 | 용도 |
|---|---|---|
| `SUTDOL_SOURCES` | `claude,codex,pi` | 읽을 세션 종류를 쉼표로 구분 |
| `CLAUDE_PROJECTS_DIR` | `~/.claude/projects` | Claude Code 세션과 프로젝트 메모리 |
| `CODEX_SESSIONS_DIR` | `$CODEX_HOME/sessions` 또는 `~/.codex/sessions` | Codex 세션 |
| `PI_CODING_AGENT_SESSION_DIR` | `~/.pi/agent/sessions` | pi 세션 |
| `LEARN_STATE_DIR` | `~/.claude/state/learn` | 모델 모드는 이 경로에, 로컬 모드는 그 아래 `local/`에 저장 |
| `LEARN_HOLDOUT_PCT` | `30` | 교훈을 숨길 비율(0~90%). 두 그룹을 비교하려면 0보다 크게 설정 |
| `LEARN_MODEL` | `haiku` | 기본 Claude 명령으로 호출할 모델 |
| `IMPROVE_MODEL_CMD` | `claude -p` | 표준 입력으로 프롬프트를 받는 명령 |
| `SUTDOL_MEMORY` | 켜짐 | `0`이면 프로젝트 메모리와 전역 규칙 반영 중단 |
| `IMPROVE_REPO` | `AGENT_CONFIG`가 있으면 그 값 | 스킬과 전역 규칙의 PR을 만들 저장소 경로 |
| `IMPROVE_BASE` | `origin/main` | PR 기준 브랜치 |
| `LEARN_ISSUE_CMD` | `python3 <repo>/claude/tools/issue-graph.py` | 버그, 설정 문제, 새 스킬 후보를 이슈로 등록 |
| `SUTDOL_SKILL_DIRS` | 에이전트 및 저장소의 스킬 폴더 | 기존 스킬을 찾을 폴더를 콜론으로 구분 |
| `CI_CMD` / `GH_CMD` / `NOTIFY_CMD` | `bash .github/ci/run.sh all` / `gh` / `hwip notify` | CI, GitHub, 알림 명령 |
| `LANE_RUNNER` | 제한 없음 | 모델 학습 세 단계를 실행할 호스트 지정 |

기본 스킬 경로는 `~/.claude/skills`, `~/.agents/skills`, `~/.codex/skills`, `~/.pi/agent/skills`와
지정한 저장소의 `agent-skills`, `claude/skills`입니다. 전체 기본값은 [config.rs](crates/core/src/config.rs)에서 확인할 수 있습니다.

## 자주 묻는 질문

### 어떤 데이터가 외부로 나가나요?

`demo`, `scan`, `local`은 모델을 호출하지 않습니다. 훅이 전달하는 교훈은 사용 중인 코딩 에이전트의 컨텍스트에 포함됩니다.
모델 모드에서는 설정한 명령에 민감한 정보를 가린 프롬프트를 보냅니다. 세션 발췌문이 포함될 수 있으며 알려진 패턴만 가립니다.
GitHub, 이슈, 알림 명령도 외부에 데이터를 보낼 수 있습니다. `scan --details`와 표준 오류에는 오류 문구나 로컬 경로가 남을 수 있습니다.

### 데이터는 어디에 저장하나요?

다른 사용자가 읽을 수 없는 폴더를 `LEARN_STATE_DIR`로 지정하세요. 각 모드는 SQLite DB(`learn.db`), 훅이 읽는 교훈 목록(`recall.json`),
노출 기록(`exposures.jsonl`)을 따로 관리합니다. 로컬 모드는 식별자, 시각, 도구·프로그램 이름과 내장 교훈을 저장하며 프롬프트와 오류 본문은 저장하지 않습니다.
로컬 명령은 실행 전 주요 상태 경로의 심볼릭 링크를 확인하고, 판정할 때 만료된 노출을 제외합니다.
모델 모드는 민감한 정보를 가린 근거도 보관합니다. 교훈 반영에 실패한 경우 CI 로그가 `~/.claude/state/self-improve/ci-logs/`에 남을 수 있습니다.

### 어떤 에이전트가 교훈을 받을 수 있나요?

Claude Code와 Codex CLI가 훅을 지원합니다. 둘 중 하나만 써도 됩니다. pi는 세션 기록만 읽습니다.
사용을 중단하려면 숫돌 훅과 예약 작업을 제거하세요.

### 아직 결과가 없는 이유는 뭔가요?

`sutdol scan`으로 세션 경로와 날짜 범위를 확인하세요. 수집이 불완전하면 규칙을 내보낼 수 없습니다.
훅과 예약 작업이 같은 모드와 상태 폴더를 쓰는지도 확인하세요.
`status`가 세는 것은 교훈의 근거가 된 세션이고, `impact`가 세는 것은 두 그룹의 비교에 쓸 수 있는 세션입니다.

### 모델 사용료는 얼마나 드나요?

모델 제공자의 요금에 따라 달라집니다. 근거 추출에는 모든 에이전트를 합쳐 하루 최대 80건을 한 번에 10건씩 모델에 보냅니다.
교훈을 정리할 때 모델을 추가로 호출합니다. 로컬 모드에서는 교훈 생성에 모델 토큰을 쓰지 않습니다.

### 실행에 실패하면 어디부터 확인하나요?

표준 오류를 읽고 모델 모드라면 `sutdol doctor`를 실행하세요. 세션을 읽지 못하면 파일 권한을 확인하고 다시 실행하세요.
교훈 반영에 두 번 실패했다면 SQLite의 `history` 표에서 `promote-failed` 사유를 확인할 수 있습니다.

## 벤치마크

[세션 처리 성능을 개선한 PR](https://github.com/tak-bro/sutdol/pull/9)에서 고정된 스냅샷으로 `sutdol retain --days 14`를 측정했습니다.
모델 대신 응답이 고정된 테스트 명령을 써서 실제 모델의 응답 시간은 제외했습니다.

| 구현 | 실행 시간 중앙값 | 최대 메모리 |
|---|---:|---:|
| 파일 전체를 한 번에 읽는 단일 스레드 | 50.06초 | 10.32 GB |
| 스트리밍, 최대 8개 스레드 | 3.85초 | 241 MB |

Apple M3 Max(CPU 16코어), macOS 27 환경에서 세 번 실행했습니다. 스냅샷에는 Claude Code 기록 13,415개(2.28 GB, 최대 파일 497 MB), Codex 221 MB, pi 34 MB가 포함됐습니다.
macOS에서 재현하려면 `claude/`, `codex/`, `pi/`가 있는 폴더를 `SUTDOL_BENCH_SNAP`으로 지정하고 [scripts/bench.sh](scripts/bench.sh)를 실행하세요.

## 개발

```sh
scripts/check.sh      # 포맷 검사, Clippy, 워크스페이스 테스트
scripts/oss-score.sh  # 오픈소스 공개 준비 항목 점검
```

숫돌은 Rust로 만든 단일 실행 파일입니다. 이름은 칼을 가는 숫돌에서 따왔습니다.

[기여 방법](CONTRIBUTING.md) · [보안 신고](SECURITY.md) · [설계와 이력](docs/design.ko.md) · [MIT](LICENSE)
