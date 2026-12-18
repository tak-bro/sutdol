# sutdol (숫돌)

스스로 개선하는 코딩 에이전트 엔진. 에이전트 세션을 관찰해 반복되는 실수에서 교훈을 뽑고, 그 교훈을 eval 로 판정해
이긴 것만 적용한다. Rust 데몬과 CLI 이고, 상태는 SQLite 에 둔다. 화면은 나중에 붙인다(mangru 탭이 DB 를 읽는 방식 포함).

## 원칙

- **자기개선의 천장은 eval 이다.** 모든 변경은 "더 나아졌나?"로 판정한다. 나아지면 남기고, 나빠지면 되돌린다.
- **같은 에이전트에게 자기 작업을 채점시키지 않는다.** 교훈 문장은 모델이 쓰지만, 판정은 holdout A/B 통계가 한다.
- **지표 하나로 채점하지 않는다.** 재발률이 줄어도 사람 교정이 늘면 막는다(교정 가드). 도구를 피하게만 만드는 교훈을 거른다.

## 로드맵

1. **M1 — learn.py 동등 이전.** agent-config `claude/tools/learn.py`(retain → consolidate → judge, holdout 판정, 교정 가드)를
   Rust 로 옮긴다. 트랜스크립트 읽기는 adapter trait 뒤에 둔다. 같은 입력으로 Python 과 Rust 결과를 비교하는 differential
   check 가 초록이면 learn.py 를 은퇴시킨다.
2. **M2 — memory 층.** CLAUDE.md·MEMORY.md 수정 제안을 같은 holdout 과 가드로 판정한다.
3. **M3 — 다중 에이전트.** Codex·pi 트랜스크립트 adapter 를 붙인다.

## learn loop

`sutdol run` 은 learn.py `run` 과 같다. retain(트랜스크립트 → 이벤트·사실) → consolidate(관찰 정리·recall.json) →
judge(holdout 판정·승격·이슈 라우팅) 순으로 돌고, 한 단계가 실패하면 stderr 에 보고하고 다음 단계를 계속한다(종료 코드 0).
개별 단계는 `sutdol retain|consolidate|judge|status` 로도 부른다.

learn.py 와 같은 환경 변수를 읽는다: `LEARN_STATE_DIR`, `LEARN_MODEL`, `LEARN_HOLDOUT_PCT`, `LEARN_ISSUE_CMD`,
`IMPROVE_MODEL_CMD`, `IMPROVE_NOW`, `IMPROVE_STATE_DIR`, `IMPROVE_REPO`, `IMPROVE_BASE`, `CLAUDE_PROJECTS_DIR`,
`LANE_RUNNER`, `CI_CMD`, `GH_CMD`, `NOTIFY_CMD`.

같은 입력에서 learn.py 와 같은 결과를 내는지는 differential harness 가 본다(agent-config 의 learn.py 필요, `AGENT_CONFIG` 로 경로 지정):

```bash
scripts/diff-learn.sh <retain|facts|consolidate|recall|judge|act|run|real|all>
```

harness 는 `LEARN_PY_REF`(기본 83eeea20…, correction guard 가 든 agent-config main)의 agent-config 와 비교한다(agent-config 에서 learn.py 는 은퇴했다).

동결된 learn.py 와 일부러 다른 곳 셋(diff 가 깨져도 되돌려 맞추지 않는다): sanitize 가 서식 문자(bidi·tag·U+034F·variation selector)도 지운다, 이슈 capture 문장 앞에 `--` 를 둔다(하네스 스텁이 비교용 로그에서 Python 꼴로 되돌린다), `load_live`·`status` 정렬에 마지막 tie-break 를 둔다.

- `retain`~`act`: 단계별 픽스처 트리에서 learn.db 표·recall.json·스텁 로그를 비교한다.
- `run`: 같은 픽스처에서 양쪽이 `run` 을 한 번 돌려 DB·recall.json·로그·stdout·stderr 를 비교한다.
- `real`: 실제 `~/.claude/projects` 의 마지막 3일을 읽기 전용으로 retain 해 events·days 를 비교한다(릴리스 빌드, 별도 임시 상태 디렉터리, 항상 실패하는 모델).
- `all`: 위를 순서대로 모두 돌리고 마지막 줄에 `diff-learn all: identical` 을 낸다.

agent-config 는 별도 전환 PR 이 날 때까지 계속 learn.py 를 돌린다.

## 개발

```bash
scripts/check.sh      # fmt · clippy -D warnings · test — 커밋 전에 초록
cargo run -p sutdol -- --version
```

커밋은 Conventional Commits, 본문까지 영어.
