# sutdol 설계 노트

[README.ko.md](../README.ko.md) 의 사용자 문서 뒤에 있는 설계와 이력이다. 코드 주석이 "learn loop" 절을 가리킨다.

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
다섯째 차이: retain 이 사람 턴마다 툴 순서를 `workflows` 표에 남기고 consolidate 가 반복 작업을 새 스킬 후보로 만든다(아래 반복 작업 절). harness 는 `workflows` 표를 덤프하지 않는다. 픽스처에 3 세션·2 일 반복 작업이 생기면 consolidate stdout 에 `workflow candidates` 줄이 더해진다.

- `real`: 실제 `~/.claude/projects` 의 마지막 3일을 읽기 전용으로 retain 해 events·days 를 비교한다(릴리스 빌드, 별도 임시 상태 디렉터리, 항상 실패하는 모델).
- `all`: `retain`·`facts`·`consolidate`·`real` 을 돌리고 마지막 줄에 `diff-learn all: identical` 을 낸다.

여섯째 차이: 판정과 recall 은 learn.py 를 따르지 않는다(아래 판정 절). 그래서 `recall`·`judge`·`act`·`run` 단계는 다르게 나오는 것이 정상이고 `all` 은 이 넷을 돌리지 않는다.

## 판정 — 매일 봐도 유효한 검정

judge 는 매일 다시 판정한다. 고정 표본용 z 검정(p < 0.1, 두 번 연속)을 매일 되풀이하면 효과 없는 교훈도 언젠가 이긴다. 시뮬레이션(하루 5세션, 숨김 30%, 200일)에서 29~42% 가 승격됐고, 실제로 `0/34 vs 1/17` 이 win 이었다(2026-12-20).

- **순차 검정** — 배정이 무작위라 효과가 없으면 재발한 세션 중 숨김 쪽의 몫이 전체 세션에서의 몫과 같다. 그 몫에 대한 우도비를 몇 가지 효과 크기에 대해 평균한 값이 증거이고, 역수가 p 다. 언제 멈춰도 거짓 승리 확률이 묶인다. 같은 조건에서 효과 없는 교훈의 승격은 1~3%, 재발을 10% → 2% 로 줄이는 교훈의 승격은 약 83% 다.
- **몫은 설정값이 아니라 관측값** — 시험 도중 `LEARN_HOLDOUT_PCT` 를 바꿔도 판정이 깨지지 않는다.
- **`flat`** — 400 세션 안에 이기지 못하면 폐기한다. 없으면 효과 없는 교훈이 recall 자리를 계속 차지한다.
- **교정 가드** — 그대로 한 번 보는 z 검정이다. 승격을 막는 쪽으로만 쓰여 예민한 편이 안전하다.
- **recall 스코프** — 교훈은 자기 스코프에서만 띄운다. 증거가 난 `bash:` 스코프는 더한다(`hook:` 교훈은 자기 호출이 없다). 증거가 난 `skill:` 스코프는 뺀다. 스킬 시작 때 미리 띄우면 세션당 한 번뿐인 기회를 실수할 자리에서 먼 곳에 쓴다. 2026-12-22 에 `skill:10x` 하나에 24개가 붙어 있었다.
- Claude 훅의 matcher 는 `*` 다. 목록에 없는 도구의 교훈(`tool:ExitWorktree`)은 한 번도 표시되지 않았다.

agent-config 의 훅도 `sutdol hook` 이다. Python 훅(`learn-recall.py`)은 agent-config 이력에만 남아 있다.

## 반복 작업 → 새 스킬 후보 (#7)

교정 → 교훈 루프는 "같은 실수"를 본다. 스킬 없이 되풀이하는 수동 작업은 실수가 아니라서 그 루프에 걸리지 않는다. 그래서 신호를 하나 더 둔다.

- **retain** — 사람이 친 턴마다 그 턴의 단계를 첫 등장 순으로 `workflows` 표에 남긴다(단계 3개 이상, 최대 20). 단계 = Bash·Code Mode `$\`…\`` 명령의 프로그램+서브커맨드(`gh`·`npm run`·`docker compose` 는 두 단어), MCP 툴 이름. 서브커맨드는 `git`·`cargo` 처럼 그것을 갖는 프로그램(허용 목록)과 스크립트(`team.sh ticket`)에만 붙인다 — 다른 프로그램의 첫 단어는 호스트·사용자·파일일 수 있다(`ssh prod-db`). 따옴표 안 텍스트·heredoc 본문(마커 줄 뒤 명령은 남는다)·`#` 주석·셸 키워드·읽기 전용 명령(`ls`·`rg`·`git status` 등)·파일 조작(`cp`·`rm`·`mkdir` 등)·인라인 인터프리터(`python3 -c`)는 단계가 아니다. 사람이 친 글은 저장하지 않는다. 턴이 슬래시 커맨드였거나 Skill 을 불렀으면 `covered`.
- **consolidate** — 모델 없이 결정적으로 센다. 후보 = 턴 안에서 연달아 나온 세 단계(3-gram)가 3 세션·서로 다른 2 일에 나왔고, `covered` 턴에서는 한 번도 안 나왔고, `SUTDOL_SKILL_DIRS` 의 어떤 `SKILL.md` 도 세 단계를 다 적지 않은 것(본문 어디든, 순서 무관 — 넓게 걸러 정밀도를 택했다). 세션 수 → 일 수 → 이름 순으로 실행마다 하나만 `kind=workflow` · `active` observation 으로 만든다. id 가 단계열에서 나오므로 한 작업은 한 번만 후보가 된다. 이미 있는 후보와 연속 두 단계를 공유하면 같은 습관을 다른 창으로 본 것이라 건너뛴다.
- **judge** — workflow observation 은 승격(`## Learned`)이나 memory 착지로 가지 않고 버그·설정과 같은 `LEARN_ISSUE_CMD capture --no-merge` 로만 간다. recall·holdout 판정은 `kind=lesson` 만 보므로 hook 에 실리지 않는다. 사람이 이슈를 보고 스킬을 만들면, 그 스킬이 도는 턴은 `covered` 가 되고 효과는 기존 holdout 루프가 본다.

문턱의 근거(2026-12-19, 한 사람의 30일 = 4,837 턴): 턴 전체 순서를 서명으로 쓰면 서로 다른 서명이 4,764 개라 후보가 1개뿐이었다(정렬 집합으로도 2개). 연속 세 단계로 바꾸자 따옴표·키워드를 거른 뒤 후보 26개가 나왔다. 실제 루틴이 섞여 있었다(`ffmpeg → hwip_file → hwip_ask`, `xcodegen → xcodebuild → xcrun devicectl`, `gh workflow run → gh run watch → gh run view`). `cargo fmt → cargo test → cargo clippy` 같은 약한 후보도 남아서 실행마다 하나씩, 강한 것부터 보낸다. 사용자 지시 텍스트의 반복은 신호로 쓰지 않는다 — 친 원문이 이슈 본문으로 나가기 때문이다.

## memory 층 (M2)

holdout 으로 이긴 lesson 은 skill: 스코프일 때만 SKILL.md 로 착지한다(M1). M2 는 나머지 winner 를 memory 파일로 착지시킨다.
판정(holdout A/B + 교정 가드)은 그대로 두고 착지만 넓힌다.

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
  (`bash`·`guarded_bash` 는 `Bash` 로 번역돼 `bash:<프로그램>` 스코프가 붙는다 — 셸 키워드·루프 머리·플래그는 프로그램이 아니라서 `for f in *; do sips …` 는 `bash:sips` 다), `user` 메시지는 사람 턴이다. edit의 `oldText`·`newText`는 호출 문맥에서 제외한다. `system` 은 버린다.
- 루트가 없으면 읽을 게 없는 것이다(완료로 센다). 파일이나 디렉터리를 못 읽으면 그 날은 열린 채로 남아 다음 run 에 다시 본다 —
  Claude 날도 같이 열려 있고, `retain:` 줄 끝에 기다리는 날짜를 적는다. 깨진 row 는 그 row 만 버린다.
- 헤드리스 `codex exec` 세션(`originator` 가 `codex_exec`)의 프롬프트는 사람 턴이 아니다(Claude 의 `sdk-cli` 와 같다). 파일 크기 상한은 없다 — 세 에이전트 모두 원본을 한 줄씩 읽는다. 상한을 두면 긴 세션 하나가 창 안의 모든 날을 열어 두어 사실 추출이 멈춘다. 심링크 `.jsonl` 은 읽지 않는다.
- 하루 사실 추출 예산은 전체 80건이다. 재시도까지 포함해 그날 시도한 건수가 가장 적은 에이전트부터 배정하고 남는 몫은 다른 에이전트가 쓴다.
- `sutdol init` 의 Codex `hooks.json` 을 붙이고 Codex `/hooks`에서 `sutdol hook --codex`의 UserPromptSubmit과 Bash PreToolUse를 신뢰하면 대화형 세션에서 교훈을 시험한다. 훅은 세션 UUID를 수집기와 같은 `codex-<rollout 파일명에서 확장자 제외>`로 변환한다. 과거 세션의 노출을 소급해서 만들지 않는다.
- 판정은 Claude와 Codex의 실제 노출 기록을 합산한다. 양쪽 각각 15세션부터 재발과 사람 교정을 비교한다. pi는 수집만 한다.
- differential harness 는 sutdol 쪽을 `SUTDOL_SOURCES=claude` 로 돌린다(learn.py 는 Claude Code 만 읽는다).

## 개발 규칙

```bash
scripts/check.sh      # fmt · clippy -D warnings · test — 커밋 전에 초록
scripts/agent-score.sh  # 에이전트 계약 점수표 — 마지막 줄 gaps=0
cargo run -p sutdol -- --version
```

커밋은 Conventional Commits, 본문까지 영어.

에이전트가 sutdol 을 부를 때 기대할 수 있는 것(하네스 요소별 증거 테스트, 실패 뒤 `fix:`·`retry:` 줄, `run --strict`)의 정본은
[agent-contract.md](agent-contract.md)다. 단계 순서는 코드가 소유한다 — 모델은 도구 없이 텍스트만 돌려주고 다음 단계를 고르지 않는다.
