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

## 개발

```bash
scripts/check.sh      # fmt · clippy -D warnings · test — 커밋 전에 초록
cargo run -p sutdol -- --version
```

커밋은 Conventional Commits, 본문까지 영어.
