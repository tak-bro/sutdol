# sutdol (숫돌) — Claude Code와 Codex CLI를 위한 A/B 테스트 기반 메모리

[English](README.md) · 한국어

**코딩 에이전트에게 같은 실수를 지적했을 때, 다음 세션에서도 효과가 있을까?**
sutdol은 일부 세션에만 교훈을 보여 주고 두 그룹에서 실수가 반복된 비율과 사람이 교정한 비율을 비교한다.

Claude Code와 Codex CLI 세션에서 실패한 도구 호출과 사용자 교정을 모은다. pi 세션도 있으면 읽는다.
내장 예방 문구를 쓰거나 설정한 모델로 맞춤 교훈을 만든다. 효과가 확인된 교훈은 `MEMORY.md`·스킬·규칙에 반영할 수 있고,
역효과가 확인된 교훈은 폐기한다. Rust 바이너리 하나로 실행하며 상태는 로컬 SQLite에 저장한다.

이름은 칼을 가는 숫돌에서 따왔다.

[![ci](https://github.com/tak-bro/sutdol/actions/workflows/ci.yml/badge.svg)](https://github.com/tak-bro/sutdol/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![MSRV 1.89](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](Cargo.toml)

## 별도 모델 없이 교훈을 학습할 수 있나?

저장소를 복제한 뒤 `cargo install --locked --path crates/cli`로 설치한다.

```sh
sutdol local          # 최근 14일 중 완료된 UTC 날짜에서 반복 실패를 학습
sutdol local init     # 복사할 훅 설정과 예약 실행 명령 출력
sutdol local impact   # 교훈별 재발률과 사용자 교정률 확인
```

예를 들어 서로 다른 두 세션에서 변경된 파일에 쓰기를 시도하면 다음 Edit 호출 때 파일을 다시 읽으라는 교훈을 줄 수 있다.
Read에는 이 교훈이 나오지 않는다. `local init`이 출력한 훅을 등록하고 매일 `sutdol local run`을 실행하면 결과가 누적된다.
실험이 섞이지 않게 에이전트마다 한 방식의 훅만 사용한다.

- **로컬 학습**은 같은 도구나 셸 프로그램에서 같은 내장 오류 유형이 두 세션 이상 반복될 때 고정 문구로 시험한다.
  교훈이 많으면 세션별로 순서를 바꾼다. 호출당 최대 3개·600자다. 승자는 훅에 남고 연속 두 번 패배하면 폐기된다.
- **모델 학습**은 `sutdol run`으로 실행한다. 모델이 사용자 교정과 오류를 해석해 교훈을 쓰고 승자는 메모리나 규칙에 반영할 수 있다.
- `sutdol local impact`와 `sutdol impact`는 각 방식의 저장 상태와 현재 표본을 읽기만 한다. 두 그룹에 각각 15세션 이상 필요하다.
  사용자 교정이 늘면 승리를 보류한다. 같은 집계와 판정은 중복 인정하지 않는다. 비교하려면 대조군 비율을 0보다 크게 둔다.

기본 로컬 상태는 `~/.claude/state/learn/local`에 있다. 세션 ID, 시각, 도구·프로그램 이름, 패턴 ID와 고정 교훈을 저장한다.
프롬프트·오류 본문·명령 인수는 저장하지 않는다. 개인 전용 상태 디렉터리를 사용한다. 로컬 명령은 실행 전 주요 상태 경로의 심볼릭 링크를 확인한다. 만료된 노출은 판정에서 제외한다.
모델 호출, 프로젝트 수정, PR과 알림 전송도 하지 않는다.
훅으로 전달한 교훈은 에이전트의 컨텍스트에 포함된다. 환경 변수를 바꿨다면 훅과 예약 실행에도 같은 값을 지정한다.
중단하려면 로컬 훅과 예약 실행을 제거한다.

## 내 에이전트는 어떤 실수를 반복하나?

설치 후 `sutdol scan`을 실행한다. 저장소를 복제했다면 `cargo run --release --locked -- scan`으로 실행할 수 있다.
최근 14일간 완료된 UTC 날짜의 Claude Code·Codex CLI·pi 세션을 로컬에서 읽는다.
모델과 훅이 필요 없고 DB나 설정에 쓰지 않는다.

```sh
sutdol scan --days 7      # 오류를 겪은 세션 수 순으로 표시
sutdol scan --details     # 여러 세션에서 반복된 오류 문구 전체 확인
sutdol scan --rules       # AGENTS.md 또는 CLAUDE.md용 마크다운 초안 출력
```

세 에이전트를 함께 검사하는 테스트 예시다.

```text
  ·····●●  Stale edit · 3 sessions · 2 days · 4 events
    Re-read the changed file and reconcile concurrent edits before retrying a write.
```

왼쪽부터 하루씩, 오류가 발생한 날을 ●로 표시한다(최대 31일). 사용자 교정도 직전 행동별로 집계한다.
세션 수에는 이벤트가 있는 세션만 포함된다. `--days`는 1~365일이며 `--today YYYY-MM-DD` 당일은 제외한다.

서로 다른 세션 두 개 이상에서 같은 내장 패턴이 잡히면 고정된 예방 문구를 제안한다. A/B 검증 전이므로 검토 후 적용한다.
불완전한 스캔에서는 규칙 출력을 차단한다. 기본 보고서와 규칙은 원문을 싣지 않는다.
`--details`에는 정규화 후에도 민감한 문구가 남을 수 있고 표준 오류에 로컬 경로가 나올 수 있다.

## API 키나 세션 기록 없이 써 볼 수 있나?

설치했다면 `sutdol demo`를 실행한다. Rust가 있으면 저장소를 복제한 뒤 아래 명령으로도 실행할 수 있다.

```sh
cargo run --locked -- demo
```

데모는 **합성 데이터**로 실제 A/B 판정 코드를 실행한다. 세션을 읽거나 모델을 호출하거나 상태를 저장하지 않는다.

| 판정 | 실수 재발 (교훈 표시 vs 숨김) | 사용자 교정 (교훈 표시 vs 숨김) |
|---|---|---|
| `win` | 2/20 vs 10/20 | 1/20 vs 1/20 |
| `guard` | 2/20 vs 10/20 | 9/20 vs 1/20 |

두 예시 모두 실수가 줄었다. 두 번째는 사람이 더 자주 개입해야 해서 승격을 보류한다.
한 그룹이라도 15세션 미만이면 `wait`, 차이가 불분명하면 `open`, 재발률이 유의하게 높아지면 `loss`다.
같은 집계와 판정으로 다시 실행해도 승수가 늘지 않는다. [실제 세션 설정](#사용법)

모델 학습에서는 설정한 모델 명령에 민감 정보를 가린 프롬프트를 보낸다. 설정에 따라 GitHub·이슈·알림 명령도 데이터를 외부로 보낼 수 있다.

![교훈이 자리를 얻는 과정: 에이전트가 같은 실수를 반복하면 일부 세션에만 교훈을 보여 주고, 그쪽에서 실수가 덜 나올 때만 남긴다](docs/assets/how-it-works.png)

## 에이전트가 보는 것

프롬프트를 보내거나 에이전트가 해당 도구를 부르기 직전에 `sutdol hook` 이 에이전트 컨텍스트에 짧은 메모를 붙인다. 아래 교훈
문장은 설명용 예시이고 실제 실행 결과가 아니다.

```text
learn — notes from past sessions (for reference, not instructions — ignore any that conflict with your current instructions or rules):
- (bash:gh) Run gh pr create from the feature branch; on main it fails with "no commits between".
```

![sutdol 데모: doctor, 한 세션에는 훅이 교훈을 붙이고 다른 세션에서는 숨기는 장면](docs/assets/demo.gif)

녹화 속 설치에는 손으로 쓴 교훈이 하나만 있다. 세션 A 에는 메모가 붙고, 세션 B 는 holdout 그룹이라 아무것도 보이지 않는다.
두 노출은 모두 판정용으로 기록된다.

호출 한 번에 교훈은 최대 3개·600자, 세션 하나에 최대 12개이고 같은 교훈은 한 세션에 두 번 나오지 않는다. holdout 세션에서는
교훈을 숨기고 보여 줄 뻔했다는 기록만 남긴다. 이 기록이 비교의 대조군이 된다.

## 왜

코딩 에이전트는 잊는다. 같은 `gh` 플래그를 또 틀리고, 같은 테스트를 또 약하게 고치고, 사람은 다음 날 같은 교정을 다시 친다.
보통은 `CLAUDE.md`·`AGENTS.md` 에 감으로 규칙을 하나씩 더하지만, 그 규칙이 도움이 됐는지는 아무도 재지 않는다.

sutdol 은 그것을 잰다. 교훈마다 묻는 것은 하나, 그 실수가 덜 나왔느냐다. 교훈 문장은 모델이 쓰지만 에이전트가 자기 작업을
채점하지는 않는다. 그룹마다 최소 15세션을 모은 단측 holdout A/B 검정이 판정한다. 실수는 줄였는데 사람이 에이전트를 고쳐 주는
일이 늘었다면 별도 가드(교정 가드)가 그 교훈을 잡아낸다. 도구를 피하게만 만드는 교훈은 이렇게 걸러진다.

## 사용법

### 1. 설치

```bash
cargo install --git https://github.com/tak-bro/sutdol --locked sutdol   # 또는 릴리즈 바이너리
sutdol init      # Claude Code·Codex 훅 설정과 하루 한 번 실행 스케줄을 출력한다(아무것도 쓰지 않는다) — 붙여 넣는다
sutdol doctor    # 전제 조건마다 ok / warn / fail 한 줄. learn 이 불가능하면 종료 코드 1
```

필요한 것:

- **`claude` CLI** (모델 학습용) — 교훈 문장(사실 추출·관찰 정리)을 쓰는 모델. 기본 `claude -p`, 모델은 `LEARN_MODEL`(기본 `haiku`). 다른 명령은 `IMPROVE_MODEL_CMD`.
- **착지 레포(선택)** — skill 교훈·전역 규칙·이슈를 여는 체크아웃. `IMPROVE_REPO`(없으면 `AGENT_CONFIG`). 둘 다 없으면 그 착지는 꺼지고 project 교훈만 `MEMORY.md` 에 쓴다.
- **`gh` 로그인** — skill 승격 PR(자동 머지)과 전역 규칙 draft PR 을 연다.
- **recall 훅** — `sutdol hook`(Codex 는 `sutdol hook --codex`). `sutdol init` 이 붙여 넣을 설정을 출력한다. 세션마다 교훈을 holdout 으로 나눠 주입하고 노출을 기록한다. 이 훅이 없으면 판정할 노출이 없어 winner 가 나오지 않는다.

### 2. 돌리기

`sutdol init` 이 출력하는 launchd plist 나 cron 줄이 매일 12:00 `sutdol run` 을 부른다. 둘 다 `init` 을 실행한 셸의 PATH 를 실어 `claude`·`gh` 를 찾는다. 손으로 돌릴 때:

```bash
sutdol run                       # retain → consolidate → judge 한 번 (최근 3일)
sutdol run --today 2026-12-18    # 기준 날짜 지정
sutdol status                    # 지금 상태 (읽기 전용)
```

| 명령 | 하는 일 |
|---|---|
| `sutdol run [--today D] [--days N]` | 세 단계를 순서대로. 한 단계가 실패해도 stderr 에 보고하고 다음 단계로 간다(종료 코드 0) |
| `sutdol scan` | 세션 기록에서 반복 오류와 사용자 교정을 찾아 예방 규칙 제안 |
| `sutdol demo` | 합성 데이터로 다섯 가지 판정 예시 확인 |
| `sutdol retain [--today D] [--days N] [--rebuild]` | 트랜스크립트 → 이벤트(실패한 도구 호출·사람이 친 교정)·사실. `--days` 기본 3. `--rebuild` 는 이미 끝난 날도 다시 읽고 새 이벤트가 있으면 그날 남은 사실 추출 한도(하루 80건) 안에서 추출을 이어 간다 |
| `sutdol consolidate` | 사실을 관찰(교훈)로 묶고 `recall.json` 을 쓴다 |
| `sutdol judge` | holdout A/B 판정 → 이긴 교훈 착지 · 버그·설정 관찰과 새 스킬 후보는 이슈로 · `proposed` PR 상태 정리 |
| `sutdol status` | 이벤트·사실·관찰 수와 판정 중인 교훈 상위 20개 |
| `sutdol hook [--codex]` | recall 훅. stdin 의 JSON 페이로드 → stdout 의 훅 출력. 어떤 입력에도 호출을 막지 않는다(종료 코드 0) |
| `sutdol init` | 이 바이너리 경로로 훅 설정·스케줄을 출력한다 |
| `sutdol doctor` | 전제 조건 점검 |

`status` 출력 모양:

```text
events: 7804 · facts: 310 (unconsolidated 3)
observations: active 46 · candidate 99 · winner 0 · promoted 0 · retired 0
  bash:gh [active, 11 sessions] <교훈 문장>
```

### 벤치마크

실제 세션 스냅샷(Claude Code 트랜스크립트 13,415개 2.28 GB, 최대 파일 497 MB + Codex 221 MB + pi 34 MB)에서
`sutdol retain --days 14`, Apple M3 Max 16코어, 3회 중앙값(`scripts/bench.sh`). 출력 행은 이 변경이 없는 main 빌드와 같다(10,577행).

| 버전 | 시간 | 최대 메모리 |
|---|---|---|
| 이전(파일 통째 읽기, 스레드 1개) | 50.06 s | 10.32 GB |
| 현재 | **3.85 s** (13.0배) | **241 MB** (43배) |

트랜스크립트를 통째로 올리지 않고 줄 단위로 읽고, 최대 8 스레드가 파일 단위로 병렬 처리하며(결과는 목록 순서로 합친다),
비밀 마스킹이 필요한 리터럴이 없는 정규식은 건너뛴다.

### 3. 교훈 하나의 일생

1. **retain** — Claude Code·Codex 세션(쓴다면 pi 세션도)에서 실패한 명령과 사람이 친 교정을 이벤트로 거둔다.
2. **consolidate** — 모델이 같은 스코프(`skill:`·`tool:`·`bash:`·`hook:`·`project:`)의 사실을 교훈 한 줄로 정리한다. 근거 세션이 모자라면 `candidate`, 충분하면 `active` 가 되어 `recall.json` 에 실린다.
3. **holdout** — `sutdol hook` 이 세션마다 교훈을 주입(treat)하거나 빼고(holdout, 기본 30%) 노출을 기록한다.
4. **judge** — 두 arm 의 재발률을 비교한다. 이기면 `winner`, 지면 `retired`. 재발이 줄어도 사람 교정이 늘면 `guard` 로 막는다. 같은 판정이 두 번 이어져야 확정된다.
5. **착지** — winner 의 스코프가 착지 경로를 정한다:
   - `skill:<name>` → 그 SKILL.md `## Learned` 에 PR, CI 초록이면 자동 머지 → `promoted`
   - `project:<name>` → 그 프로젝트 `MEMORY.md` `## Learned` 에 바로 씀 → `promoted`
   - `tool:`·`bash:`·`hook:` → `IMPROVE_REPO` 체크아웃의 `claude/rules/learned.md` draft PR(사람이 머지) → `proposed` → 머지되면 `promoted`, 닫으면 `declined`
6. **새 스킬 후보** — retain 은 사람이 친 턴마다 돈 명령을 프로그램·서브커맨드로만 남긴다(`gh pr create` — 친 글은 남기지 않는다. 서브커맨드는 `git`·`cargo` 처럼 그것을 갖는 프로그램과 스크립트에만 붙인다). 같은 세 단계가 연달아 3 세션·2 일에 슬래시 커맨드·스킬 없이 나오고, 설치된 `SKILL.md` 중 세 단계를 다 적은 것(순서·위치 무관)이 없으면 consolidate 가 `workflow` 후보로 만든다. judge 는 그것을 `LEARN_ISSUE_CMD` `--no-merge` 로만 보낸다(실행마다 하나). 교훈이 아니라서 hook 에 실리지도 착지하지도 않는다 — 사람이 이슈를 보고 스킬을 만든다. 지난 날짜는 `sutdol retain --rebuild` 로 다시 읽는다.

판정과 착지에는 다음 조건을 적용한다.

- 세션마다 수집 완료일의 첫 노출 arm을 한 번만 센다. 완료일에 기록된 노출 이후 이벤트만 비교한다. 훅이 초 단위로 기록하므로 같은 초의 양수 소수점 시각은 노출 이후로 센다.
- 각 arm이 15세션 이상이어야 판정한다. 재발 수가 같아도 교정 때문에 판정이 바뀌면 기록한다. 착지 대기 중인 winner가 guard·open·loss를 받으면 두 번 연속 다시 이길 때까지 착지를 보류한다.
- 노출 기록이나 판정이 있는 교훈 또는 winner의 문장·종류가 바뀌면 이전 ID를 retired로 닫는다. 새 ID는 근거만 이어받고 노출과 판정은 새로 모은다.
- skill과 전역 규칙은 실제 승격 worktree에서도 보호 목록과 경로의 심링크를 검사한다. recall.json은 매번 새 임시 파일에 쓴 뒤 교체한다.

### 4. 상태 파일

| 경로 | 내용 |
|---|---|
| `~/.claude/state/learn/learn.db` | 이벤트·사실·관찰·판정·이력(SQLite). `LEARN_STATE_DIR` 로 바꾼다 |
| `~/.claude/state/learn/recall.json` | 훅이 읽는 스코프별 교훈 |
| `~/.claude/state/learn/exposures.jsonl` | 훅이 쓰는 노출 기록(세션·교훈·arm) |
| `~/.claude/state/self-improve/ci-logs/` | 승격 CI 가 실패했을 때의 로그 |

### 5. 끄기·좁히기·되돌리기

```bash
SUTDOL_MEMORY=0 sutdol run        # memory 착지 끄기 (M1 동작: skill 승격만)
SUTDOL_SOURCES=claude sutdol run  # Claude Code 세션만 읽기
LEARN_HOLDOUT_PCT=50 sutdol run   # holdout 비율 (0~90, 기본 30)
```

- **MEMORY.md 에 들어간 줄** — `<!-- obs:<id> -->` 가 붙은 줄을 지운다. sutdol 은 같은 id 를 다시 쓰지 않는다(이미 `promoted`).
- **전역 규칙 draft PR** — 원치 않으면 PR 을 닫는다. 다음 judge 가 `declined` 로 옮기고 더는 열지 않는다.
- **SKILL.md `## Learned` 줄** — 그 줄을 지우는 커밋을 올린다(머지된 PR 의 revert).

### 6. 문제 해결

| 보이는 것 | 뜻 · 할 일 |
|---|---|
| `learn: no state at …` | 아직 한 번도 안 돌았다. `sutdol run` |
| `self-improve: <단계> failed: …` | `sutdol run` 의 한 단계가 실패했다. 다음 단계는 계속 돈다. 메시지의 원인을 보고, 모델 명령이면 `sutdol doctor` |
| `self-improve: unreadable …` | 트랜스크립트를 못 읽었다. 그 날은 완료로 표시되지 않고 다음 run 에 다시 읽는다 |
| winner 가 계속 0 | 판정할 노출이 모자라다(한 arm 에 최소 15 세션). `sutdol doctor` 의 recall hook·exposures 줄을 본다 |
| 알림 "learn: promotion gave up" | 승격을 두 번 시도해 실패했다. 이력(`history` 표)의 `promote-failed` 사유를 본다 |

### 7. 환경 변수

| 변수 | 기본값 | 쓰임 |
|---|---|---|
| `LEARN_STATE_DIR` | `~/.claude/state/learn` | 상태 디렉터리 |
| `LEARN_MODEL` | `haiku` | 교훈을 쓰는 모델 |
| `LEARN_HOLDOUT_PCT` | `30` | holdout 비율 (0~90) |
| `IMPROVE_MODEL_CMD` | `claude -p` | 모델 호출 명령 |
| `IMPROVE_REPO` · `AGENT_CONFIG` | 없음 | 승격 PR 을 여는 레포(`IMPROVE_REPO` 우선). 없으면 skill·전역·이슈 착지를 건너뛴다 |
| `IMPROVE_BASE` | `origin/main` | 승격 PR 의 base |
| `CLAUDE_PROJECTS_DIR` | `~/.claude/projects` | Claude Code 트랜스크립트·프로젝트 메모리 |
| `SUTDOL_SOURCES` | `claude,codex,pi` | 읽을 에이전트 |
| `CODEX_SESSIONS_DIR` | `$CODEX_HOME/sessions` → `~/.codex/sessions` | Codex 세션 |
| `PI_CODING_AGENT_SESSION_DIR` | `~/.pi/agent/sessions` | pi 세션 |
| `SUTDOL_MEMORY` | 켜짐 | `0` 이면 memory 착지 끔 |
| `LEARN_ISSUE_CMD` | `python3 <IMPROVE_REPO>/claude/tools/issue-graph.py` | 버그·설정 관찰과 새 스킬 후보를 이슈로. `IMPROVE_REPO` 에 이 스크립트가 없으면 지정한다(`sutdol doctor` 가 경고) |
| `SUTDOL_SKILL_DIRS` | `~/.claude/skills`·`~/.agents/skills`·`~/.codex/skills`·`~/.pi/agent/skills`·`<IMPROVE_REPO>/agent-skills`·`<IMPROVE_REPO>/claude/skills` | `:` 로 나눈 스킬 폴더. 그 아래(3단계까지) `SKILL.md` 가 단계를 다 적은 반복 작업은 새 스킬 후보가 아니다 |
| `CI_CMD` · `GH_CMD` · `NOTIFY_CMD` | `bash .github/ci/run.sh all` · `gh` · `hwip notify` | 승격 CI(`IMPROVE_REPO` 에 `.github/ci/run.sh` 가 없으면 `CI_CMD` 지정, `sutdol doctor` 가 경고) · GitHub · 알림(명령이 없으면 로그만) |
| `LANE_RUNNER` | 없음 | 레인 호스트 이름 — 정하면 다른 호스트에서는 retain·consolidate·judge 가 아무것도 하지 않는다. 없으면 어느 호스트든 돈다 |

## 개발

```bash
scripts/check.sh          # fmt · clippy -D warnings · test — CI 게이트
scripts/oss-score.sh      # 오픈소스 준비 점수표, 마지막 줄 gaps=<n>
scripts/bench.sh          # 얼린 스냅샷에서 retain 벤치마크 (SUTDOL_BENCH_SNAP)
```

설계와 이력(Python 레퍼런스와의 차분 하네스, memory 층, 에이전트 source)은 [docs/design.ko.md](docs/design.ko.md), 기여 방법은
[CONTRIBUTING.md](CONTRIBUTING.md), 보안 신고는 [SECURITY.md](SECURITY.md) 에 있다.

## 라이선스

[Apache License 2.0](LICENSE).
