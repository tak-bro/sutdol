# sutdol (숫돌)

[English](README.md) · 한국어

**AI 코딩 에이전트를 위한 스스로 개선하는 메모리.** Claude Code·Codex CLI·pi 세션을 관찰해 에이전트가 되풀이하는 실수를 한 줄
교훈으로 뽑고, 교훈마다 holdout 세션 그룹과 A/B 로 비교해 실수를 실제로 줄인 것만 남긴다. Rust 바이너리 하나, 상태는
SQLite. 이미 쓰는 모델로 보내는 마스킹된 텍스트 말고는 아무것도 머신 밖으로 나가지 않는다.

## 원칙

- **자기개선의 천장은 eval 이다.** 모든 변경은 "더 나아졌나?"로 판정한다. 나아지면 남기고, 나빠지면 되돌린다.
- **같은 에이전트에게 자기 작업을 채점시키지 않는다.** 교훈 문장은 모델이 쓰지만, 판정은 holdout A/B 통계가 한다.
- **지표 하나로 채점하지 않는다.** 재발률이 줄어도 사람 교정이 늘면 막는다(교정 가드). 도구를 피하게만 만드는 교훈을 거른다.

## 사용법

### 1. 설치

```bash
cargo install --git https://github.com/tak-bro/sutdol --locked sutdol   # 또는 릴리즈 바이너리
sutdol init      # Claude Code·Codex 훅 설정과 하루 한 번 실행 스케줄을 출력한다(아무것도 쓰지 않는다) — 붙여 넣는다
sutdol doctor    # 전제 조건마다 ok / warn / fail 한 줄. learn 이 불가능하면 종료 코드 1
```

필요한 것:

- **`claude` CLI** — 교훈 문장(사실 추출·관찰 정리)을 쓰는 모델. 기본 `claude -p`, 모델은 `LEARN_MODEL`(기본 `haiku`). 다른 명령은 `IMPROVE_MODEL_CMD`.
- **착지 레포(선택)** — skill 교훈·전역 규칙·이슈를 여는 체크아웃. `IMPROVE_REPO`(없으면 `AGENT_CONFIG`). 둘 다 없으면 그 착지는 꺼지고 project 교훈만 `MEMORY.md` 에 쓴다.
- **`gh` 로그인** — skill 승격 PR(자동 머지)과 전역 규칙 draft PR 을 연다.
- **recall 훅** — `sutdol hook`(Codex 는 `sutdol hook --codex`). `sutdol init` 이 붙여 넣을 설정을 출력한다. 세션마다 교훈을 holdout 으로 나눠 주입하고 노출을 기록한다. 이 훅이 없으면 판정할 노출이 없어 winner 가 나오지 않는다. learn-recall.py(agent-config)와 같은 동작이고 정합 테스트(`crates/core/tests/hook.rs`)로 고정한다.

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
| `sutdol retain [--today D] [--days N] [--rebuild]` | 트랜스크립트 → 이벤트(실패한 도구 호출·사람이 친 교정)·사실. `--days` 기본 3. `--rebuild` 는 이미 끝난 날도 다시 읽고 새 이벤트가 있으면 남은 일일 예산 안에서 사실 추출을 재개한다 |
| `sutdol consolidate` | 사실을 관찰(교훈)로 묶고 `recall.json` 을 쓴다 |
| `sutdol judge` | holdout A/B 판정 → 이긴 교훈 착지 · 버그·설정 관찰은 이슈로 · `proposed` PR 상태 정리 |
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
| 0.1.0 스트리밍 전 | 50.06 s | 10.32 GB |
| 현재 | **3.85 s** (13.0배) | **241 MB** (43배) |

트랜스크립트를 통째로 올리지 않고 줄 단위로 읽고, 최대 8 스레드가 파일 단위로 병렬 처리하며(결과는 목록 순서로 합친다),
비밀 마스킹이 필요한 리터럴이 없는 정규식은 건너뛴다.

### 3. 교훈 하나의 일생

1. **retain** — Claude Code·Codex·pi 세션에서 실패한 명령과 사람이 친 교정을 이벤트로 거둔다.
2. **consolidate** — 모델이 같은 스코프(`skill:`·`tool:`·`bash:`·`hook:`·`project:`)의 사실을 교훈 한 줄로 정리한다. 근거 세션이 모자라면 `candidate`, 충분하면 `active` 가 되어 `recall.json` 에 실린다.
3. **holdout** — learn-recall 훅이 세션마다 교훈을 주입(treat)하거나 빼고(holdout, 기본 30%) 노출을 기록한다.
4. **judge** — 두 arm 의 재발률을 비교한다. 이기면 `winner`, 지면 `retired`. 재발이 줄어도 사람 교정이 늘면 `guard` 로 막는다. 같은 판정이 두 번 이어져야 확정된다.
5. **착지** — winner 의 스코프가 착지 경로를 정한다:
   - `skill:<name>` → 그 SKILL.md `## Learned` 에 PR, CI 초록이면 자동 머지 → `promoted`
   - `project:<name>` → 그 프로젝트 `MEMORY.md` `## Learned` 에 바로 씀 → `promoted`
   - `tool:`·`bash:`·`hook:` → `IMPROVE_REPO` 체크아웃의 `claude/rules/learned.md` draft PR(사람이 머지) → `proposed` → 머지되면 `promoted`, 닫으면 `declined`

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
| 레인 출력 `self-improve: learn failed: …` | 바이너리가 없거나 `sutdol run` 이 0 이 아닌 코드로 끝났다. `~/.cargo/bin/sutdol --version` 확인, 없으면 설치 |
| `self-improve: unreadable …` | 트랜스크립트를 못 읽었다. 그 날은 완료로 표시되지 않고 다음 run 에 다시 읽는다 |
| winner 가 계속 0 | 판정할 노출이 모자라다(한 arm 에 최소 15 세션). learn-recall 훅이 켜져 있는지, `exposures.jsonl` 이 쌓이는지 본다 |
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
| `LEARN_ISSUE_CMD` | `python3 <IMPROVE_REPO>/claude/tools/issue-graph.py` | 버그·설정 관찰을 이슈로. `IMPROVE_REPO` 에 이 스크립트가 없으면 지정한다(`sutdol doctor` 가 경고) |
| `CI_CMD` · `GH_CMD` · `NOTIFY_CMD` | `bash .github/ci/run.sh all` · `gh` · `hwip notify` | 승격 CI(`IMPROVE_REPO` 에 `.github/ci/run.sh` 가 없으면 `CI_CMD` 지정, `sutdol doctor` 가 경고) · GitHub · 알림(명령이 없으면 로그만) |
| `LANE_RUNNER` | 없음 | 레인 호스트 이름 — 정하면 다른 호스트에서는 retain·consolidate·judge 가 아무것도 하지 않는다. 없으면 어느 호스트든 돈다 |

## 로드맵

1. **M1 — learn.py 동등 이전.** agent-config `claude/tools/learn.py`(retain → consolidate → judge, holdout 판정, 교정 가드)를
   Rust 로 옮긴다. 트랜스크립트 읽기는 adapter trait 뒤에 둔다. 같은 입력으로 Python 과 Rust 결과를 비교하는 differential
   check 가 초록이면 learn.py 를 은퇴시킨다.
2. **M2 — memory 층 (완료).** CLAUDE.md·MEMORY.md 수정 제안을 같은 holdout 과 가드로 판정한다. 착지는 아래 "memory 층 (M2)" 절.
3. **M3 — 다중 에이전트 (완료).** Codex·pi 트랜스크립트 adapter 를 붙인다. 착지는 아래 "에이전트 source (M3)" 절.

## learn loop

`sutdol run` 은 learn.py `run` 과 같다. retain(트랜스크립트 → 이벤트·사실) → consolidate(관찰 정리·recall.json) →
judge(holdout 판정·승격·이슈 라우팅) 순으로 돌고, 한 단계가 실패하면 stderr 에 보고하고 다음 단계를 계속한다(종료 코드 0).
개별 단계는 `sutdol retain|consolidate|judge|status` 로도 부른다.

learn.py 와 같은 환경 변수를 읽는다: `LEARN_STATE_DIR`, `LEARN_MODEL`, `LEARN_HOLDOUT_PCT`, `LEARN_ISSUE_CMD`,
`IMPROVE_MODEL_CMD`, `IMPROVE_NOW`, `IMPROVE_STATE_DIR`, `IMPROVE_REPO`, `IMPROVE_BASE`, `CLAUDE_PROJECTS_DIR`,
`LANE_RUNNER`, `CI_CMD`, `GH_CMD`, `NOTIFY_CMD`. sutdol 만 읽는 것: `SUTDOL_MEMORY`, `SUTDOL_SOURCES`, `CODEX_SESSIONS_DIR`,
`CODEX_HOME`, `PI_CODING_AGENT_SESSION_DIR`(아래 두 절).

같은 입력에서 learn.py 와 같은 결과를 내는지는 differential harness 가 본다(agent-config 의 learn.py 필요, `AGENT_CONFIG` 로 경로 지정):

```bash
scripts/diff-learn.sh <retain|facts|consolidate|recall|judge|act|run|real|all>
```

harness 는 `LEARN_PY_REF`(기본 83eeea20…, correction guard 가 든 agent-config main)의 agent-config 와 비교한다(agent-config 에서 learn.py 는 은퇴했다).

동결된 learn.py 와 일부러 다른 곳 넷(diff 가 깨져도 되돌려 맞추지 않는다): sanitize 가 서식 문자(bidi·tag·U+034F·variation selector)도 지운다, 이슈 capture 문장 앞에 `--` 를 둔다(하네스 스텁이 비교용 로그에서 Python 꼴로 되돌린다), `load_live`·`status` 정렬에 마지막 tie-break 를 둔다, 첫 줄이 Claude Code 재읽기 알림(`… unchanged since you read it (same size and mtime) …`)인 오류 row 는 이벤트로 거두지 않는다(첫 줄만 본다 — 뒷줄의 같은 문구는 인용된 출력이라 남긴다) — 실패가 아니라 "이미 읽은 사본을 써라"는 안내다(12-10~17 오류 이벤트 7,741건 중 1,071건, 그걸로 교훈 6개가 생겼다). `real` 은 learn.py 쪽 DB 에서 그 row 를 지운 뒤 비교한다. 그 밖에 `SUTDOL_MEMORY` 를 켜면 act·run 도 일부러 갈라진다(아래 memory 층) — harness 는 sutdol 쪽을 `SUTDOL_MEMORY=0` 으로 돌린다.

- `retain`~`act`: 단계별 픽스처 트리에서 learn.db 표·recall.json·스텁 로그를 비교한다.
- `run`: 같은 픽스처에서 양쪽이 `run` 을 한 번 돌려 DB·recall.json·로그·stdout·stderr 를 비교한다.
- `real`: 실제 `~/.claude/projects` 의 마지막 3일을 읽기 전용으로 retain 해 events·days 를 비교한다(릴리스 빌드, 별도 임시 상태 디렉터리, 항상 실패하는 모델).
- `all`: 위를 순서대로 모두 돌리고 마지막 줄에 `diff-learn all: identical` 을 낸다.

agent-config 는 별도 전환 PR 이 날 때까지 계속 learn.py 를 돌린다.

## memory 층 (M2)

holdout 으로 이긴 lesson 은 skill: 스코프일 때만 SKILL.md 로 착지한다(M1). M2 는 나머지 winner 를 memory 파일로 착지시킨다.
판정(holdout A/B + 교정 가드)은 M1 그대로고, 착지만 넓힌다.

- **`project:<name>`** — 그 프로젝트의 Claude Code auto-memory `<CLAUDE_PROJECTS_DIR>/<dir>/memory/MEMORY.md` 의 `## Learned` 에
  `- <text> <!-- obs:<id> -->` 한 줄을 직접 쓴다(git 밖, 자동 적용). `<dir>` 은 `project_name(dir)` 역매칭으로 찾는다.
  같은 obs id 는 두 번 들어가지 않는다(멱등). 성공하면 `promoted`.
- **`tool:`·`bash:`·`hook:`** — `IMPROVE_REPO` 의 `claude/rules/learned.md`(보호 경로)에 draft PR 을 연다. **사람이 머지한다 —
  `gh pr merge` 를 부르지 않는다.** `IMPROVE_REPO` 에 `claude/rules/` 가 있고 그 경로가 보호 목록(`.claude/team-protected`)에 있을 때만(목록 파일이 있는데 읽을 수 없어도 보호로 본다)
  연다. 열린 PR 이 이미 있으면 새로 열지 않는다. PR 을 열면 observation 은 PR url 과 함께 한 트랜잭션으로 `proposed` 가 된다.
- **사람 확인 없음(project)** — project lesson 은 사람이 보지 않고 MEMORY.md 에 쓴다(자동 착지 결정). 줄마다 `<!-- obs:<id> -->` 가 붙어 있어 손으로 찾아 지울 수 있다. sutdol 은 스스로 줄을 지우지 않는다.
- **`proposed → promoted|declined`** — 다음 judge 가 PR 상태를 읽어 머지됐으면 `promoted`, 닫혔으면 `declined` 로 옮긴다. 열려 있거나
  `gh` 가 실패하면 그대로 두고 다음 run 에 다시 본다. url 없는 `proposed` 는 `winner` 로 되돌려 다시 시도한다. `proposed` 동안에도
  recall.json 에는 winner 와 같은 순위·스코프 상한으로 남는다(머지 전에는 규칙 파일에 없으니 주입이 유일한 전달 경로).
- **거부** — 쓰지 않고 `promote-failed` 로 남긴다(시도 횟수는 skill 경로와 같다): 맞는 projects 디렉터리가 없거나 둘 이상이다(이름이
  겹치면 쓰지 않는다 — 한계), 프로젝트 디렉터리·`memory/`·`MEMORY.md` 가 심링크거나 일반 파일·디렉터리가 아니다, 결과가 200줄을 넘는다
  (Claude Code 는 앞 200줄만 읽는다), 전역 대상이 없거나 보호 경로가 아니다. 쓰기는 같은 디렉터리의 새 임시 파일(`create_new`)에 쓰고
  rename 한다 — 미리 심어 둔 심링크를 따라가지 않는다.
- **`SUTDOL_MEMORY`** — 기본 켜짐. `0`(또는 `false`·`off`)이면 M1 동작 그대로다. differential harness 는 sutdol 쪽에 `0` 을 넘긴다.
  켜면 act·run 이 learn.py 와 일부러 다르다(project·tool·bash·hook lesson winner 를 착지시킨다).

## 에이전트 source (M3)

retain 은 Claude Code 말고 Codex CLI·pi 의 세션에서도 실패한 명령(error)과 사람이 친 교정(correction)을 이벤트로 거둔다. adapter 가
원본 row 를 Claude Code 모양 row 로 번역할 뿐이라 retain·consolidate·judge 는 그대로다. 세션 id 는 `codex-<파일 이름>`·`pi-<파일 이름>`,
프로젝트 이름은 세션 cwd 를 Claude Code 디렉터리 인코딩으로 바꿔 구하니 같은 레포의 Claude 세션과 같은 `project:` 스코프가 된다.

- **`SUTDOL_SOURCES`** — 쉼표 목록(`claude`, `codex`, `pi`; 공백·대소문자 무시, 모르는 이름은 버린다). 비었거나 없으면 `claude,codex,pi`.
  읽는 순서는 항상 claude, codex, pi 다.
- **Codex** — `CODEX_SESSIONS_DIR`, 없으면 `$CODEX_HOME/sessions`, 없으면 `~/.codex/sessions` 아래 `YYYY/MM/DD/*.jsonl`. `event_msg` 의
  `CommandExecution` 은 exit code 가 0 이 아니면 error, `UserMessage`(옛 파일은 `user_message`)는 사람이 친 턴이다. 구형과 신형이 섞이면 연속된 같은 내용의 두 형식만 한 턴으로 센다. developer·주입된
  `response_item` 메시지는 사람 턴이 아니다.
- **pi** — `PI_CODING_AGENT_SESSION_DIR`, 없으면 `~/.pi/agent/sessions` 아래 `<cwd 인코딩>/*.jsonl`. `toolResult` 의 `isError` 는 error
  (`bash`·`guarded_bash` 는 `Bash` 로 번역돼 `bash:<프로그램>` 스코프가 붙는다), `user` 메시지는 사람 턴이다. edit의 `oldText`·`newText`는 호출 문맥에서 제외한다. `system` 은 버린다.
- 루트가 없으면 읽을 게 없는 것이다(완료로 센다). 파일이나 디렉터리를 못 읽으면 그 날은 열린 채로 남아 다음 run 에 다시 본다 —
  Claude 날도 같이 열려 있다. 깨진 row 는 그 row 만 버린다.
- 헤드리스 `codex exec` 세션(`originator` 가 `codex_exec`)의 프롬프트는 사람 턴이 아니다(Claude 의 `sdk-cli` 와 같다). Codex·pi 파일은 64 MiB 를 넘으면 건너뛰고(stderr 한 줄) 그 날을 열어 두며, 심링크 `.jsonl` 은 읽지 않는다.
- 하루 사실 추출 예산은 전체 80건이다. 재시도까지 포함해 그날 시도한 건수가 가장 적은 에이전트부터 배정하고 남는 몫은 다른 에이전트가 쓴다.
- `sutdol init` 의 Codex `hooks.json` 을 붙이고 Codex `/hooks`에서 `sutdol hook --codex`의 UserPromptSubmit과 Bash PreToolUse를 신뢰하면 대화형 세션에서 교훈을 시험한다. 훅은 세션 UUID를 수집기와 같은 `codex-<rollout 파일명에서 확장자 제외>`로 변환한다. 과거 세션의 노출을 소급해서 만들지 않는다.
- 판정은 Claude와 Codex의 실제 노출 기록을 합산한다. 양쪽 각각 15세션부터 재발률과 사람 교정률을 비교한다. pi는 수집만 한다.
- differential harness 는 sutdol 쪽을 `SUTDOL_SOURCES=claude` 로 돌린다(learn.py 는 Claude Code 만 읽는다).

## 개발

```bash
scripts/check.sh      # fmt · clippy -D warnings · test — 커밋 전에 초록
cargo run -p sutdol -- --version
```

커밋은 Conventional Commits, 본문까지 영어.
