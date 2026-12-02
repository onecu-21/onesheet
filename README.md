# OneSheet

Windows용 스프레드시트입니다. Rust와 [GPUI](https://github.com/zed-industries/zed)로 만듭니다. 지원하는 파일은 **xlsx와 csv**입니다.

A minimal spreadsheet app for Windows (xlsx and csv), written in Rust with GPUI. Early development; the interface is in Korean.

> ⚠️ **개발 초기 단계입니다.** 저장한 파일을 Microsoft Excel에서 여는 호환성은 아직 확인하지 못했습니다. 중요한 파일은 사본으로 사용하세요.

## 기능

- 표 편집: 한글 입력, 범위 선택, 데이터 끝으로 이동, 복사·잘라내기·붙여넣기, 실행 취소
- 수식과 재계산 ([IronCalc](https://github.com/ironcalc/IronCalc) 엔진)
- 서식 표시: 글꼴 모양과 색, 채우기, 테두리, 맞춤, 표시 형식, 병합한 칸, 틀 고정, 시트 탭
- xlsx 저장: 바뀐 칸만 다시 쓰고 차트, 그림 등 다른 내용은 원본 그대로 둡니다.
- 채우기 색: 선택한 칸에 색을 넣거나 지웁니다. xlsx에 저장되며 csv에는 저장되지 않습니다.
- 인쇄(`Ctrl`+`P`): Windows 인쇄 창의 미리보기. 현재 시트를 인쇄하고, 조금 넓은 표는 한 쪽 너비에 맞춰 줄입니다. Excel의 기본값처럼 눈금선은 인쇄하지 않습니다.
- csv: UTF-8과 CP949를 읽고 같은 인코딩으로 저장합니다. 고치지 않은 값(`007`, `1.50`)은 글자 그대로 남고, 수식처럼 보이는 값은 실행하지 않습니다.
- 처음 덮어쓰기 전의 원본은 `.bak`으로 남깁니다.
- 터치스크린: 끌기는 스크롤, 탭은 칸 선택, 두 번 탭은 칸 편집, 길게 누른 채 끌면 범위 선택. 마지막 입력이 터치면 단추가 커지고 "키보드"(Windows 터치 키보드) 단추가 나타납니다. GPUI의 Windows 부분에 터치 입력을 더한 `patches/gpui_windows`로 동작하며, 터치 주입으로 스크롤을 확인했습니다.

## 아직 안 되는 것

- 채우기 색 밖의 서식 바꾸기, 행·열 삽입과 삭제, 너비 조절, 시트 추가·이름 변경
- 정렬·필터, 차트 표시와 인쇄
- 인쇄 영역·여백 같은 xlsx의 인쇄 설정은 쓰지 않습니다.
- 여러 칸에 펼쳐지는 새 배열 수식은 xlsx로 저장할 수 없습니다.
- 병합한 칸은 값만 붙여넣습니다. 복사한 칸 하나를 넓은 범위에 반복해 붙여넣지 않습니다.
- 칸의 링크를 붙여넣어도 xlsx에는 저장되지 않습니다.
- 글꼴은 항상 맑은 고딕으로 보여 주며, 자동 줄 바꿈은 표시하지 않습니다.
- 저장한 파일을 Microsoft Excel에서 여는 확인은 아직 하지 않았습니다.

## 내려받기

[Nightly 빌드](https://github.com/onecu-21/onesheet/releases/tag/nightly)에서 받습니다. 매일 밤 최신 코드로 만드는 개발 중 버전입니다. (Windows 11 x64)

| 파일 | 용도 |
|---|---|
| `onesheet-nightly-windows-x64.msi` | 설치. 현재 사용자에게만 설치하며 관리자 권한이 필요 없습니다. 시작 메뉴·바탕화면 바로가기를 만들고 `.xlsx`, `.csv`를 "기본 앱" 목록에 등록합니다. 설치 화면의 "기본 앱으로 사용" 체크박스(기본은 켜짐)를 켜 두면 다른 프로그램이 차지하지 않은 확장자는 onesheet가 기본이 되며, 이미 기본 앱을 고르셨다면 Windows 설정에서 바꿔야 합니다(처음 설치하면 그 화면을 열어 줍니다). 이미 설치되어 있으면 실행 중인 앱을 닫고 새 버전으로 업데이트합니다. |
| `onesheet-nightly-windows-x64.exe` | 설치 없이 바로 실행 |
| `onesheet-nightly-windows-x64.zip` | 실행 파일과 라이선스 묶음 |

코드 서명이 없어 SmartScreen 경고가 나올 수 있고, 스마트 앱 컨트롤이 켜진 PC에서는 차단될 수 있습니다. 외부 라이브러리의 라이선스는 `THIRD-PARTY-LICENSES.txt`에 있습니다.

## 빌드

Rust(버전은 `rust-toolchain.toml`)와 Windows용 C++ 빌드 도구가 필요합니다. PowerShell에서 실행합니다.

```powershell
cargo run --release -- 파일.xlsx
cargo test
```

창 없이 변환할 수도 있습니다.

```powershell
onesheet.exe --convert 입력.csv 출력.xlsx
onesheet.exe --print-to-pdf 입력.xlsx 출력.pdf
```

## 라이선스

[Apache-2.0](LICENSE)
