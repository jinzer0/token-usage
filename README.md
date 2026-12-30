# token-usage

로컬에 저장된 Codex·GJC·Claude Code 세션 로그와 OpenCode SQLite 데이터베이스를 읽어 세션별·기간별 토큰 사용량을 집계하는 CLI·TUI 도구입니다.

[MIT License](LICENSE) · [출처 및 제3자 라이선스](#출처-및-제3자-라이선스)

## Quick Install

Linux(glibc)와 macOS에서 Rust toolchain 없이 최신 GitHub Release 바이너리를 설치합니다. 두 OS 모두 x86_64와 ARM64를 지원합니다.

```bash
curl -fsSL https://raw.githubusercontent.com/jinzer0/token-usage/main/install.sh | sh
```

기본 설치 경로는 `$HOME/.local/bin`입니다. 다른 경로를 쓰려면:

```bash
TOKEN_USAGE_INSTALL_DIR=/usr/local/bin \
  sh -c "$(curl -fsSL https://raw.githubusercontent.com/jinzer0/token-usage/main/install.sh)"
```

설치 후 확인 및 업데이트:

```bash
token-usage --version
token-usage update
```

## Update

GitHub Releases에서 현재 OS/아키텍처에 맞는 최신 릴리스를 다운로드하고 `SHA256SUMS`를 검증한 뒤 현재 실행 파일을 교체합니다.

```bash
# 최신 버전으로 업데이트
token-usage update

# 설치 없이 새 버전 여부만 확인
token-usage update --check

# 특정 버전으로 설치 (예: v0.13.0 또는 0.13.0)
token-usage update 0.13.0

# 이미 같은 버전이어도 강제 재설치
token-usage update --force
```

GitHub API 요청 제한에 걸리면 `GITHUB_TOKEN`(또는 `GH_TOKEN`) 환경 변수를 설정해 재시도할 수 있습니다.

## Manual Install

1. https://github.com/jinzer0/token-usage/releases 에서 자신의 OS/architecture에 맞는 archive를 다운로드합니다.
2. 압축을 풉니다.
3. `token-usage` 바이너리를 `$PATH`에 포함된 디렉터리로 복사합니다.

예:

```bash
curl -LO https://github.com/jinzer0/token-usage/releases/download/v0.13.0/token-usage-v0.13.0-aarch64-apple-darwin.tar.gz
tar -xzf token-usage-v0.13.0-aarch64-apple-darwin.tar.gz
mkdir -p ~/.local/bin
mv token-usage ~/.local/bin/
token-usage --version
```

Release에는 `SHA256SUMS`가 포함되며, `install.sh`는 가능한 환경에서 checksum을 검증합니다.

## 지원 범위

- Codex 로그: 기본 경로 `~/.codex`
  - `sessions/**/*.jsonl` 스캔
  - `session_index.jsonl`에서 `name`, `thread_name`, `title` 순으로 비어 있지 않은 이름을 찾고 세션별 마지막 유효 이름을 사용합니다.
  - 명시적 서브에이전트 부모 관계를 따라 최상위 부모에 사용량 합산
- GJC 로그: 기본 경로 `~/.gjc/agent/sessions`
  - `**/*.jsonl` 스캔
  - 중복 assistant usage 메시지 제거
  - 서브에이전트 사용량을 최상위 부모에 합산하고 branch별 reasoning effort 보존
- OpenCode SQLite: 기본 경로 `~/.local/share/opencode/opencode.db`
  - `XDG_DATA_HOME`이 설정되면 `$XDG_DATA_HOME/opencode/opencode.db`
  - `OPENCODE_DB`는 절대 경로 또는 OpenCode 데이터 디렉터리 기준 상대 경로
  - `--opencode-db <FILE>`로 정확한 DB 파일 경로 지정 가능
  - 모든 하위 세션을 최상위 부모에 한 번만 합산하며 모델과 메시지 사용일은 보존
  - 비용 계산과 OpenCode 전용 화면은 제공하지 않음
- 출력 형식
  - 기본 텍스트 요약
  - 세션 상세 보기
  - 기간별 집계 테이블
  - JSON 출력
  - TUI 보기

## 개발 환경 실행

```bash
cargo run -- [OPTIONS] [SESSION]
```

릴리스 바이너리 빌드:

```bash
cargo build --release
./target/release/token-usage [OPTIONS] [SESSION]
```

## 사용법

```text
token-usage [OPTIONS] [SESSION]
token-usage update [OPTIONS] [VERSION]
```

### 주요 옵션

| 옵션 | 설명 |
| --- | --- |
| `--client <all|codex|gjc|opencode>` | 스캔할 클라이언트 선택. 기본값은 `all` |
| `--today` | 로컬 timezone 기준 오늘 record만 포함 |
| `--since <7d|30d|YYYY-MM-DD>` | 지정 시점 이후 record만 포함 |
| `--until <YYYY-MM-DD>` | 지정 날짜까지의 record만 포함. 해당 날짜 전체를 포함 |
| `--group-by <day|week|month>` | 기간별 bucket 테이블 출력 |
| `--json` | 집계 결과를 pretty JSON으로 출력 |
| `--verbose` | 캐시 토큰, record 수 등 추가 정보 출력 |
| `--tui` | 터미널 UI로 결과 표시 |
| `--codex-home <PATH>` | Codex 홈 경로 override |
| `--gjc-home <PATH>` | GJC 세션 로그 루트 override |
| `--opencode-db <FILE>` | OpenCode SQLite 파일 경로 override |
| `[SESSION]` | 특정 세션 상세 출력. 세션 id, prefix, 이름 prefix, `client:id` 사용 가능 |

`--json`과 `--tui`는 동시에 사용할 수 없습니다.

### 서브에이전트 세션 합산

GJC·Codex·OpenCode 모두 기본적으로 정상 하위 세션의 사용량을 최상위 부모에 한 번만 합산합니다. CLI·JSON·TUI에는 루트 ID와 루트 이름만 표시하며, 하위 ID의 별도 행이나 선택 별칭은 없습니다. 모델·effort·캐시·추론·사용 날짜와 전체 토큰 총량은 보존합니다.

부모 관계는 기간 필터와 무관하게 해석합니다. 사용량 없이 헤더만 있는 부모도 계보에 남고, 조회 기간 안의 실제 사용량만 루트에 더합니다. 루트의 시작 시각은 포함된 사용량의 최초 시각, 마지막 사용 시각은 기간 필터 전 전체 계보의 최종 사용 시각입니다. 부모 로그가 누락되면 마지막으로 확인 가능한 조상에 합산하고 경고합니다. 순환에 연결된 세션은 원래 ID별로 유지하고 경고하며 사용량을 버리지 않습니다.

Codex는 `session_meta.payload.parent_thread_id` 또는 `session_meta.payload.source.subagent.thread_spawn.parent_thread_id`의 명시적 부모를 사용합니다. 일반 fork의 `forked_from_id`, 공유 `session_id`, 이름·시간·깊이만으로는 관계를 추정하지 않습니다. 명시적 관계가 없으면 독립 세션입니다. GJC의 기존 부모 필드도 명시적 증거로 사용합니다.

GJC·Codex에서 같은 세션의 부모 증거가 서로 충돌하면 해당 세션의 나가는 부모 연결만 제외하고 경고합니다. 충돌한 세션 자체와 그 세션을 가리키는 정상 자식의 사용량은 유지합니다. 제목 패치나 뒤늦은 단일 부모 기록으로 이미 수집한 충돌 증거를 덮어쓰지 않습니다.

### OpenCode 회계와 읽기 안전성

```bash
token-usage --client opencode --today --verbose
token-usage --client opencode --opencode-db /path/to/opencode.db --json
token-usage --client opencode --tui
token-usage --client opencode opencode:ROOT_SESSION_ID
```

정상 하위 세션은 최상위 부모의 ID와 이름으로 표시합니다. 하위 ID에 대한 별도 선택 별칭은 없습니다. 기간 밖에 생성되거나 자체 사용량이 없는 부모도 계보에 유지하며, 오늘 조회는 **오늘의 메시지 사용량만** 부모 아래 합산합니다. 실제 부모가 없는 고아는 독립 루트로 유지합니다. 순환 계보는 진단과 함께 원래 세션 ID로 보존하여 무한 탐색이나 중복 집계를 막습니다.

설치본 OpenCode **1.18.35**의 저장 코드를 확인한 정규화:

- 저장된 `input`은 캐시를 제외한 입력, `output`은 추론을 제외한 출력입니다.
- `input_total = input + cache.read + cache.write`
- `output_total = output + reasoning`이며 추론을 총합에 다시 더하지 않습니다.
- `total_tokens = input_total + output_total`
- 모델은 `provider/model`로 구분합니다. 구분자와 `%`는 escape하여 이름 충돌을 막습니다.
- assistant 메시지당 저장된 사용량을 한 번만 계산합니다. 같은 사용량을 담은 `step-finish` part와 세션 요약은 추가 합산하지 않습니다.
- 필수 토큰 필드가 없거나 유효하지 않으면 추정하지 않고 진단 후 건너뜁니다. 유효한 사용량이 저장된 중단 메시지는 포함합니다.
- 날짜는 메시지 `time.created`의 밀리초 시각을 사용합니다. 유효한 시각이 없는 레코드는 기존 날짜 필터 정책을 따릅니다.

확인 근거는 설치 바이너리 SHA-256 `8c3c351b138cfe35905ab11846a1373f1beea590aee7eda412fb765b72c79d82`의 Bun JavaScript입니다. `getUsage` 정규화는 byte offset `67578535`, 통계 합계는 `65185836`/`65185927`, 메시지와 part 저장은 `65900134`, 메시지 생성 루프는 `65954500`–`65957500`에서 확인했습니다. 다른 저장 형식으로 자동 전환하지 않습니다.

DB는 SQLite의 읽기 전용 연결과 일관된 읽기 transaction으로 조회합니다. 원본 내용 수정, 마이그레이션, 강제 checkpoint, 복사 또는 쓰기 권한으로 재시도하지 않습니다. 실행 중 WAL의 committed 데이터도 읽지만, SQLite의 공유 메모리(`-shm`) 조정까지 포함한 **파일시스템 쓰기 0회**를 보장한다는 뜻은 아닙니다.

DB 누락·손상·읽기 실패와 행별 오류는 진단으로 표시합니다. 기본 경로 누락은 warning, 명시한 파일 누락은 error이며 다른 유효한 소스 결과는 유지합니다. SQLite 스캔 카운터는 파일 1개, 줄 0개로 기록합니다. OpenCode 또는 `all` 선택에서 선택된 레코드의 토큰 합계가 `u64`를 넘으면 집계 전에 명시 오류로 종료하며 값을 포화시키거나 조용히 버리지 않습니다.

DB 전체나 대화 본문을 메모리에 올리지 않지만, 세션 계보와 메시지별 토큰 메타데이터는 유지하므로 메모리는 레코드 수에 비례합니다. 큰 DB는 초기 조회와 TUI 새로고침이 오래 걸릴 수 있습니다. 시간 제한보다 정확성과 읽기 안전성을 우선합니다.

## 예시

전체 요약:

```bash
token-usage
```

오늘 사용량:

```bash
token-usage --today
```

최근 7일 사용량:

```bash
token-usage --since 7d
```

최근 30일을 일별로 집계:

```bash
token-usage --since 30d --group-by day
```

특정 날짜 범위:

```bash
token-usage --since 2026-09-01 --until 2026-09-10
```

월별 집계:

```bash
token-usage --group-by month
```

GJC 로그만 요약:

```bash
token-usage --client gjc
```

상세 토큰 정보를 포함한 요약:

```bash
token-usage --verbose
```

특정 세션 상세 보기:

```bash
token-usage gjc:01K4EXAMPLESESSIONID
```

JSON으로 내보내기:

```bash
token-usage --json --since 7d
```

테스트 fixture 같은 별도 경로를 스캔:

```bash
token-usage --codex-home tests/fixtures/codex --gjc-home tests/fixtures/gjc
```

TUI 실행:

```bash
token-usage --tui
```

## 기간 필터 정책

- 기간 필터가 없으면 timestamp가 없는 record도 기존처럼 포함합니다.
- `--today`, `--since`, `--until` 중 하나라도 활성화되면 timestamp가 없는 record는 기간 집계에서 제외됩니다.
- 제외된 timestamp 없는 record 수는 `source_counts.records_missing_timestamp_filtered`에 기록됩니다.
- 범위 밖 record 수는 `source_counts.records_time_filtered`에 기록됩니다.
- `--today`와 날짜 기반 필터는 사용자의 local timezone 기준입니다.

## 기본 텍스트 출력

요약 출력은 세션별로 다음 값을 보여줍니다.

```text
client session total input output reasoning
```

- `client`: `codex`, `gjc` 또는 `opencode`
- `session`: 세션 이름이 있으면 이름, 없으면 세션 id
- `total`: 총 토큰 수
- `input`: 입력 토큰 수
- `output`: 출력 토큰 수
- `reasoning`: 확인된 reasoning 토큰 수
  - `+`가 붙으면 일부 레코드에서 reasoning 토큰이 명시되지 않았다는 뜻입니다.

`--group-by`를 사용하면 기간별 테이블을 출력합니다.

```text
date         total       input       output      reasoning   records
2026-09-08    1,210,430     850,220     210,310     149,900       12
```

## 세션 상세 출력

`SESSION` 인자를 넘기면 해당 세션의 모델별, reasoning effort별 사용량을 보여줍니다.

세션 선택자는 다음 방식으로 해석됩니다.

1. `client:id`와 정확히 일치
2. 세션 id 전체 또는 prefix
3. 세션 이름 전체 또는 prefix

여러 세션이 동시에 매칭되면 ambiguous 에러와 후보 목록을 출력합니다.

## JSON 구조

`--json` 출력의 최상위 구조는 다음 필드를 포함합니다.

- `generated_at`: 집계 생성 시각
- `totals`: 현재 필터 범위 전체의 정확한 토큰 합계
- `models`: 현재 필터 범위의 모델별 토큰 합계 목록(effort 구분 없이 모델별 `tokens`, `record_count`, `session_count` 집계, 총 토큰 내림차순)
- `sessions`: 세션별 집계 목록
- `timeline`: `--group-by` 사용 시 기간 bucket 목록
- `periods`: TUI/요약용 today, 7 days, 30 days token totals
- `diagnostics`: 파싱 중 발생한 경고/오류
- `source_counts`: 스캔 파일 수, 읽은 줄 수, emit/skip/filter record 수, missing/empty root 등

`sessions`는 총 토큰 수 내림차순으로 정렬됩니다. 각 세션의 `last_used_at`는 기간 필터 적용 전 유효한 사용 기록의 마지막 시각이며, 시각이 없으면 `null`입니다. 날짜별 인덱스는 TUI 내부 데이터로 JSON에 중복 저장하지 않습니다.

날짜·세션 집계는 [Tokscale에서 이식한 코드](#출처-및-제3자-라이선스)를 사용합니다. 명시적 `u64` 합계와 checked 오류 처리를 사용하고, 모델·추론 강도·캐시·추론 미상 정보를 보존합니다. 합계 overflow는 어느 소스를 선택하든 오류로 보고하며 부분 snapshot을 출력하지 않습니다.

Codex의 `session_meta`/`turn_context`/`event_msg.token_count` 원시 로그를 읽고, 같은 누적 사용량이 반복되는 알림은 다시 더하지 않습니다. GJC의 원시 `input`은 캐시와 별개이므로 입력 총량에는 `cacheRead`와 `cacheWrite`를 포함합니다. 추론 토큰을 출력에 다시 더하지 않으며 명시된 총량은 별도로 보존합니다.

## TUI

```bash
token-usage --tui
```

| 화면 | 구성 | 최소 크기 |
| --- | --- | --- |
| `1 Sessions` | 세션별 최근 7일 활동, 캐시 읽기 비율, 토큰 합계를 비교합니다. 오른쪽에는 선택한 세션의 상세 내역이 표시됩니다. 80열 미만에서는 상세만 표시합니다. | 40열 × 10행 |
| `2 Dates` | 창 너비에 맞춰 사용일별 누적 막대를 표시합니다. 아래 비교표에서 날짜를 클릭하거나 휠로 이동할 수 있습니다. 110열 × 24행부터 날짜를 클릭할 수 있는 12주 히트맵이 함께 표시됩니다. 110열 이상에서 높이가 12~15행이면 날짜·세션·상세를 가로 3열로 표시합니다. | 80열 × 16행 또는 110열 × 12행 |
| `3 Models` | 모델별 토큰 비중과 추세, 트리맵, 순위, 상위 세션과 추론 상세를 표시합니다. | 80열 × 14행 |
| `4 Claude` | Claude Code 기록만 표시하는 독립 작업 영역입니다. `4`를 반복해서 누르면 Sessions → Dates → Models → Overview → Flow 순으로 전환합니다. | 각 화면과 동일 |
| `5 Overview` | 총 토큰, 세션 수, 사용일 수, 최대 사용일, 날짜 미상 토큰을 요약합니다. 클라이언트별 일일 사용량은 최근 최대 28일의 누적 영역 그래프와 12주 달력에서 볼 수 있습니다. | 80열 × 16행 |
| `6 Flow` | 클라이언트 → 모델 → 캐시 읽기·신규 입력·출력으로 이어지는 토큰 흐름을 생키 다이어그램으로 표시합니다. | 80열 × 16행 |

창을 조절하면 현재 선택을 기준으로 표시할 행과 패널을 다시 계산합니다. Sessions에서는 목록 아래에 5행 이상 남고 목록 폭이 50열 이상이면 검색에 맞는 프로젝트별 순위가 표시됩니다. 여유가 더 있으면 선택한 프로젝트의 일별 추세도 표시합니다. Dates의 비교표는 세션 목록 아래에 60열 × 6행 이상 남을 때 표시됩니다.

Models는 110열 × 22행부터 왼쪽에 순위와 일별 그래프를 쌓고 오른쪽 전체 높이를 상세 패널에 할당합니다. 기본 그래프는 최근 28일을 표시하며 30일 필터에서는 30일을 모두 표시합니다. 최대 사용일과 일평균은 선택 기간 전체를 기준으로 계산합니다. 검색해도 모델 점유율의 분모는 클라이언트와 기간 필터를 적용한 전체 토큰입니다.

세션 이름이 없으면 프로젝트 폴더명과 현지 시작 시각을 조합해 `api-gateway · 12/24 14:32`처럼 표시합니다. 둘 중 하나라도 없으면 짧은 세션 ID를 사용합니다. 좁은 화면에서는 시간 위주로 줄여 표시합니다. 전체 ID는 상세 패널을 아래로 스크롤해 확인할 수 있고, 목록에서는 전체 ID로도 검색할 수 있습니다.

Sessions에서 `t`를 누르면 표 대신 세션 트리맵이 표시됩니다. Models에서는 같은 키로 트리맵을 확대하거나 표로 돌아갑니다. 타일 면적은 검색 결과의 토큰 사용량에 비례합니다. 타일과 범례에서 같은 번호가 같은 항목을 가리킵니다. 이름이나 수치가 들어가지 않는 작은 타일은 범례에서 확인하세요. 타일이나 범례를 클릭하면 상세 패널이 바뀝니다. 타일이 많으면 일부는 `Other`로 묶습니다. 전체 항목과 토큰 수가 0인 항목은 표에서 확인할 수 있습니다.

Sessions의 막대 높이와 Models 목록의 히트맵 색은 각각 검색 결과 전체의 최근 7일 중 가장 큰 셀을 기준으로 합니다. Models 상세의 색 농도는 선택한 모델의 일별 최댓값을 기준으로 합니다. 전체 기간에서는 마지막 사용일, 기간 필터가 있으면 오늘이 마지막 칸입니다. 캐시 읽기 비율은 전체 입력 토큰 중 캐시에서 읽은 비중입니다. 원본 기록에서 캐시 읽기와 미캐시 입력의 합이 입력 총량을 초과하면, 해당 기록을 포함하는 범위의 캐시 비율은 표시하지 않습니다. 원본 토큰 수와 JSON 필드는 유지합니다.

Overview와 Flow에는 클라이언트·기간 필터가 적용됩니다. 목록 검색과 날짜 고정은 이 두 화면의 총량에 영향을 주지 않습니다. Flow에서는 작은 모델들을 `Other`로 묶습니다. 입력과 출력의 합계가 보고된 총량과 다르거나 위의 캐시 검증을 통과하지 못한 경우, 해당 사용량은 `Unknown`으로 표시합니다.

Flow는 한 글자에 2×4개의 점을 배치하는 점자 문자로 그립니다. 왼쪽 경로는 클라이언트별로, 오른쪽 경로는 모델별로 색을 구분합니다. 사용량이 큰 경로끼리의 교차를 우선 줄이도록 모델 순서를 정합니다. `j/k`, 방향키, 마우스 휠로 모델을 선택하거나 모델 이름을 클릭하면 양쪽 경로가 함께 강조됩니다. `Esc` 또는 같은 모델을 다시 클릭하면 강조를 해제합니다. 공간이 충분하면 아래에 모델별 점유율과 캐시 읽기 비율, 미캐시 입력, 캐시 쓰기, 출력, 추론 토큰이 표시됩니다. 이 표에서도 행을 클릭해 경로를 선택할 수 있습니다.

터미널의 True Color, 256색, ANSI 색상을 지원합니다. `COLORFGBG`의 마지막 값이 7 또는 15이면 밝은 배경용 색상을 적용합니다. `NO_COLOR=1`에서는 히트맵을 기호로 구분하며 Flow를 표로 표시합니다.

주요 키:

```text
1 / 2 / 3      기본 작업 영역의 Sessions / Dates / Models 탭
4              Claude 전용 작업 영역 열기 및 하위 화면 전환
5 / 6          기본 작업 영역의 Overview / Flow 탭
t              Sessions 또는 Models에서 표와 트리맵 전환
Tab/Shift-Tab   패널 이동 (←/→도 가능)
j/k 또는 ↑/↓   현재 패널의 날짜·세션·모델 이동, Flow에서 모델 경로 강조
g / G          현재 패널 맨 위 / 맨 아래 이동 (Home/End, PgUp/PgDn 지원)
[ / ]          Dates 탭에서 과거·최근 방향으로 사용일 이동
J/K            상세 패널 스크롤
c              클라이언트 필터 순환 (All → Codex → GJC → OpenCode)
f              기간 필터 순환 (All → Today → 7d → 30d)
F / n          임의 N일 기간 필터 입력 (1~9999)
/              세션·워크스페이스 경로 검색 (확정 후 Esc로 해제)
v              상세 내역 전환 (Models 표는 폭에 따라 Input, Output, Cache 열 우선 표시)
d              선택 세션을 고정해 Dates 탭 열기
p              날짜 탐색의 세션 고정 켜기·끄기
s              최신순 / 토큰 사용량순 전환 (Models 탭은 토큰/세션/이름순)
r              새로고침
?              도움말
q / Ctrl+C     종료 (마우스 클릭·휠 스크롤 지원)
```

Sessions와 Dates의 기본 정렬은 세션 전체의 마지막 사용 기록 최신순입니다. 시작 시각이나 파일 수정 시각을 사용하지 않으며, 시각 미상은 마지막에 둡니다. `s`의 토큰순은 Sessions에서 현재 기간 전체, Dates에서 선택 날짜의 사용량 기준입니다. 동률은 세션 ID와 클라이언트로 안정적으로 정렬합니다. 기간 필터가 있어도 최신순의 시각은 필터 전 전체 기록 기준입니다.

Dates에서는 날짜별 전체 합계를 비교할 수 있습니다. 증감은 이전 사용일 기준이며, 기록이 없는 날짜를 가짜 0일로 채우지 않습니다. 토큰이 0이어도 유효한 기록이 있는 날짜는 표시하고, 날짜 미상 기록은 `Unknown date`에서 조회합니다. `d` 또는 `p`로 세션을 고정하면 그 세션의 사용 날짜를 빠르게 넘길 수 있고, 세션 목록에서는 그날의 다른 세션도 비교할 수 있습니다. 다른 세션을 선택하면 고정을 해제합니다.

Sessions와 Dates에서 검색은 세션 목록만 필터하며 날짜의 전체 합계를 바꾸지 않습니다. Models에서는 모델명으로 검색합니다. 모델 비중의 분모는 클라이언트와 기간 필터를 적용한 전체 토큰 수이며 검색으로 제외된 부분은 빈 막대로 표시합니다. 새로고침과 탭 전환은 유효한 날짜·세션·정렬을 유지하고, 사라진 선택은 안내와 함께 복구합니다. 새로고침 실패 시 이전 데이터와 선택을 유지합니다. 검색 입력 중 명령 문자는 검색 내용이며 Enter로 확정하거나 Esc로 취소합니다. OpenCode 날짜는 기존 최상위 부모 귀속을 유지한 메시지 사용 시각을 따릅니다.

## 개발

TUI는 Ratatui 기반입니다. 탭과 검색·기간 입력에는 `ratcn`, 세션 표에는 `ratatui-widgettable`을 사용합니다. `tui-chart`의 Canvas, StackedAreaChart, CalendarHeatmap, Treemap 레이아웃을 사용하고 Flow는 Ratatui의 점자 문자로 그립니다. 색상과 강조 규칙은 `src/ui/theme.rs`와 `src/ui/theme/palette.rs`에, 목록의 열 제목·히트맵·스크롤·클릭 위치 계산은 `src/ui/widgets/table.rs`에 모았습니다.

검증 명령:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
```

현재 통합 테스트는 다음 동작을 검증합니다.

- Codex fixture 파싱과 index 기반 세션 이름 반영
- GJC duplicate message 제거와 parent session 유지
- GJC·Codex 다단계 roll-up, 무사용 부모, 고아·순환·부모 충돌과 일반 fork 제외
- 루트 합산의 기간 필터·세부 토큰·모델·effort 보존 및 CLI·JSON·TUI 표시
- malformed JSONL, 누락 필드, invalid timestamp, unknown reasoning effort, empty/missing directory
- Codex cumulative stale/reset 처리
- 기간 필터와 day/week/month grouping
- `--json`과 `--tui` 동시 사용 runtime validation
- 잘못된 `--since`, `--group-by`, inverted range 처리
- OpenCode SQLite 계층·모델·날짜·누락/손상·WAL 읽기·갱신 및 합계 overflow
- 세션별 로컬 날짜·날짜 미상 분할, 날짜별 세션 참조와 합계 보존
- 두 탭·3열 최소 크기·세션 고정·최신순/당일 토큰순·선택 유지

## Release

- `.github/workflows/ci.yml`: PR/main push에서 Linux x86_64와 ARM64 각각 fmt, clippy, test 실행
- `.github/workflows/release.yml`: `v*` tag push 시 release archive와 `SHA256SUMS` 생성

### 0.13.0 변경 사항

- 프로젝트에 MIT 라이선스를 적용했습니다. 배포 파일에는 프로젝트 `LICENSE`와 Tokscale의 원본 MIT 고지를 담은 `THIRD_PARTY_NOTICES`가 함께 들어갑니다.
- 집계할 때 같은 모델명을 공유하고 루트 세션 정보를 한 번만 복사하도록 개선했습니다.
- 캐시 수치가 잘못된 기록이 섞이면 TUI에서 해당 범위의 캐시 비율을 숨깁니다. 원본 토큰 수와 CLI JSON 형식은 유지됩니다.
- Rust에서 `TokenStats`를 직접 생성하는 경우 새 필드 `cache_input_inconsistent`를 지정하거나 `..Default::default()`를 사용하세요.

### 0.12.0 변경 사항

- TUI 상단 탐색과 요약을 두 줄로 통일했습니다. 창 크기와 검색 결과 수에 따라 표와 그래프가 자동으로 재배치됩니다.
- Sessions에 프로젝트별 사용량과 추세, Dates에 날짜 비교표, Models에 점유율 막대와 일별 추세를 추가했습니다.
- Overview에서 모델과 프로젝트 순위, 캐시 효율을 함께 볼 수 있습니다. Flow에서 경로를 선택하면 해당 모델의 통계가 표시됩니다. 큰 트리맵 타일에는 최근 활동과 캐시 읽기 비율이 표시됩니다.
- Claude 기록이 비어 있으면 스캔 경로와 재검색 방법을 안내합니다. 날짜 옵션으로 기록이 모두 제외된 경우에는 필터 조정 방법을 안내합니다.

### 0.11.0 변경 사항

- `token-usage update` 셀프 업데이트 서브커맨드를 추가했습니다. GitHub Releases에서 현재 OS·아키텍처용 릴리스를 다운로드하고 `SHA256SUMS` 체크섬을 검증한 뒤 현재 실행 파일을 원자적으로 교체합니다.
- `--check`(새 버전 확인만 수행), `--force`(동일 버전 강제 재설치), `[VERSION]`(특정 태그/버전 설치) 옵션과 `GITHUB_TOKEN`/`GH_TOKEN` 인증을 지원합니다.

### 0.10.0 변경 사항

- Flow에 2×4 점자 문자로 그린 생키 다이어그램을 적용했습니다. 클라이언트와 모델을 색으로 구분하고 사용량이 큰 경로의 교차를 줄였습니다. `j/k`, 방향키, 휠 또는 클릭으로 모델의 경로를 강조하고 `Esc`로 해제할 수 있습니다.
- Sessions와 Models의 트리맵에 번호와 클릭 가능한 범례를 추가했습니다. 타일이 너무 작아도 토큰 수와 점유율을 확인할 수 있습니다.
- Codex의 `thread_name`을 인식합니다. 세션 이름이 없으면 프로젝트와 현지 시작 시각을 표시하며, 이 정보도 없으면 짧은 ID를 사용합니다. TUI에서 전체 ID는 상세 패널에 표시합니다.
- 탭과 선택 영역의 채도를 낮추고 좁은 터미널에서 긴 이름과 수치가 잘리는 경우를 줄였습니다.

### 0.9.1 변경 사항

- Linux ARM64용 실행 파일을 릴리즈에 추가했습니다. `install.sh`는 `aarch64`와 `arm64`를 자동으로 인식합니다.

### 0.9.0 변경 사항

- `5 Overview`에서 클라이언트별 누적 사용량, 주간 활동 히트맵과 주요 지표를 비교할 수 있습니다.
- `6 Flow`에서 클라이언트와 모델별로 토큰이 캐시 읽기, 신규 입력, 출력에 얼마나 쓰였는지 확인할 수 있습니다.
- Sessions 표에 7일 사용량 그래프와 캐시 읽기 게이지를 추가했습니다. Sessions와 Models에서 `t`를 누르면 표와 트리맵을 전환합니다.
- Dates에 일별 누적 막대와 클릭 가능한 12주 달력을 추가했습니다. Models에서는 점유율, 추세와 트리맵을 함께 표시합니다.
- Claude 전용 작업 영역에서도 다섯 화면을 모두 사용할 수 있습니다. `4`를 반복해서 눌러 전환합니다.
- 창 크기와 터미널 색상 지원에 맞춰 레이아웃과 강조 표시를 조정하고 마우스 이동 시 불필요한 화면 갱신을 줄였습니다.

### 0.8.0 변경 사항

- TUI 내비게이션·상태 표시 및 화면별 반응형 레이아웃 개편 (`1 Sessions` 40×10 이상 지원, `2 Dates` 상단 7일 요약/가로 3열 자동 전환, `3 Models` 110×20 이상 좌측 탭 메뉴 전환)
- `Sessions`·`Models` 상세 패널 상단 최대 7일 일별 사용량 차트(`charts.rs`), 모델 비중 막대 및 `Models` 화면 모델명 검색 추가
- `unicode-segmentation` 기반 텍스트 폭·자르기 처리 개선 및 Codex 0.180 로그 호환 검증

### 0.7.0 변경 사항

- Claude Code JSONL 로그(`~/.claude/projects/**/*.jsonl`, `~/.config/claude/projects`, `CLAUDE_CONFIG_DIR`, `--claude-home`) 전용 파서 추가 (스트리밍 청크 중복 제거, 서브에이전트 부모 세션 롤업, `output_tokens_details.thinking_tokens` 추론 토큰 집계, `aiTitle`/`customTitle`/`summary` 세션명 추출)
- 기존 집계(Codex · GJC · OpenCode)와 완전 분리된 격리 구조: 기본/`--client all`에서는 Claude를 제외하고 `--client claude` 명시 시에만 단독 집계
- TUI `4 Claude` 전용 탭 및 독립 서브뷰(`Sessions` · `Dates` · `Models`) 추가 (메인·Claude 간 선택/필터/검색/스크롤 상태 독립 보존, Claude 스캔 실패 시 메인 TUI 무중단 격리)

### 0.6.1 변경 사항

- `--json` 출력 최상위(`totals` 바로 아래)에 현재 필터 기간 동안의 모델별 토큰 합계(`models`: `model`, `tokens`, `record_count`, `session_count`, effort 구분 없음) 필드 추가

### 0.6.0 변경 사항

- TUI `3 Models` 탭(일별 토큰 추세 Sparkline 차트 + 모델별 집계·effort·상위 세션)과 클라이언트(`c`)·기간(`f` 프리셋, `F`/`n` 임의 N일) 즉시 필터 추가
- Codex(`cwd`/`runtime_workspace_roots`)·GJC(`cwd`)·OpenCode(`directory`) 세션 워크스페이스 경로 추출 및 TUI 상세 표시·`/` 경로 검색·CLI/JSON 출력 지원
- 세션 상세에 `today / 7d / 30d / Nd / all` 다기간 요약, 캐시 히트율, 레코드 수, 스크롤 인디케이터, Narrow 위치 표시 추가
- `unicode-width` 기반 CJK 폭 계산, 검색 확정 후 `Esc` 해제, `Ctrl+C` 종료, 마우스 클릭/휠 스크롤, Dates 컴팩트 레이아웃·증감 색상 및 CLI `--tui <SESSION>` / `--group-by <...> <SESSION>` 연동
- Codex·GJC typed `Deserialize` + 64KB 버퍼 재사용 + `std::thread::scope` 병렬 파일 파싱, OpenCode SQLite CTE 쿼리 최적화 및 3소스 병렬 스캔으로 전체 스캔 속도 대폭 향상

### 0.5.0 변경 사항

- GJC·Codex 서브에이전트 사용량을 최상위 부모에 합산하고 CLI·JSON·TUI에 루트만 표시
- 사용량 없는 부모와 기간 밖 계보 유지, 부모 충돌·고아·순환 진단
- 전체 토큰·캐시·추론·모델·effort·날짜 배분 보존 및 OpenCode 기존 동작 유지
- 소스 간 부모 충돌 격리·self-loop·고아와 실제 CLI·TUI 회귀 검증 추가

### 0.4.0 변경 사항

- Sessions/날짜 탭과 날짜·세션·모델 상세 3열 탐색, 날짜 비교 및 세션 고정
- 전체 마지막 사용 시각과 선택 날짜 사용량에 따른 정렬, 검색·새로고침·리사이즈 선택 유지
- tokscale 파생 집계와 checked 산술, 모델·추론 강도별 정확한 수치 및 날짜 미상·영 토큰 보존
- Codex 원시 payload 및 GJC 캐시 정규화 보완, 배포 archive에 MIT 제3자 고지 포함

지원 archive:

```text
token-usage-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz
token-usage-vX.Y.Z-aarch64-unknown-linux-gnu.tar.gz
token-usage-vX.Y.Z-aarch64-apple-darwin.tar.gz
token-usage-vX.Y.Z-x86_64-apple-darwin.tar.gz
token-usage-vX.Y.Z-x86_64-pc-windows-msvc.zip
```

모든 배포 압축 파일에 실행 파일, `README.md`, [LICENSE](LICENSE), [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES)가 포함됩니다.

## 제한 사항

- 토큰 집계는 로컬 JSONL 로그와 OpenCode SQLite만 읽습니다. 원격 API나 계정 사용량 페이지는 조회하지 않습니다(`token-usage update` 실행 시에만 GitHub Releases API를 조회합니다).
- 로그 포맷이 바뀐 경우 일부 레코드는 diagnostic warning과 함께 건너뜁니다.
- Codex cumulative counter는 증가분으로 계산하며, stale/reset으로 보이는 값은 중복 방지를 위해 skip합니다.

## 출처 및 제3자 라이선스

`token-usage`는 [MIT 라이선스](LICENSE)로 배포합니다. 저작권은 Kim Jin-Yeong과 token-usage 기여자에게 있습니다.

### Tokscale

날짜별·세션별 토큰을 집계하는 [로컬 코드](src/aggregate/tokscale.rs)는 [Junho Yeo의 Tokscale](https://github.com/junhoyeo/tokscale)에서 [원본 집계기](https://github.com/junhoyeo/tokscale/blob/d4d1c751856e25913bce97bfbd7b254308863239/crates/tokscale-core/src/aggregator.rs)를 이식해 구현했습니다. 원본의 저작권 표기 `Copyright (c) 2025 Junho Yeo`와 MIT 라이선스 전문은 [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES)에 보존합니다.

[후속 변경 검토 기준](https://github.com/junhoyeo/tokscale/blob/c9a2fe2c18da4ca380149ae19d67a7f08d594fb6/crates/tokscale-core/src/aggregator.rs)에서 반복 문자열 공유와 캐시 수치 검증 방식을 참고했습니다. [집계 설계 문서](docs/adr/0001-tokscale-aggregation.md)에 원본과의 차이 및 적용 범위를 기록했습니다.
