# OneSheet

Windows용 스프레드시트입니다. Rust와 [GPUI](https://github.com/zed-industries/zed)로 만듭니다. 지원하는 파일은 **xlsx와 csv**입니다.

A minimal spreadsheet app for Windows (xlsx and csv), written in Rust with GPUI. Early development.

## 기능

- 표 편집: 한글 입력, 범위 선택, 데이터 끝으로 이동, 복사·잘라내기·붙여넣기, 실행 취소
- 수식과 재계산 ([IronCalc](https://github.com/ironcalc/IronCalc) 엔진)
- 서식 표시: 글꼴 모양과 색, 채우기, 테두리, 맞춤, 표시 형식, 병합한 칸, 틀 고정, 시트 탭
- xlsx 저장: 바뀐 칸만 다시 쓰고 차트, 그림 등 다른 내용은 원본 그대로 둡니다.
- csv: UTF-8과 CP949를 읽고 같은 인코딩으로 저장합니다. 고치지 않은 값(`007`, `1.50`)은 글자 그대로 남고, 수식처럼 보이는 값은 실행하지 않습니다.
- 처음 덮어쓰기 전의 원본은 `.bak`으로 남깁니다.

## 아직 안 되는 것

- 서식 바꾸기, 행·열 삽입과 삭제, 너비 조절, 시트 추가·이름 변경
- 인쇄, 정렬·필터, 차트 표시
- 여러 칸에 펼쳐지는 새 배열 수식은 xlsx로 저장할 수 없습니다.
- 병합한 칸은 값만 붙여넣습니다. 복사한 칸 하나를 넓은 범위에 반복해 붙여넣지 않습니다.
- 칸의 링크를 붙여넣어도 xlsx에는 저장되지 않습니다.
- 글꼴은 항상 맑은 고딕으로 보여 주며, 자동 줄 바꿈은 표시하지 않습니다.
- 저장한 파일을 Microsoft Excel에서 여는 확인은 아직 하지 않았습니다.

## 빌드

Rust(버전은 `rust-toolchain.toml`)와 Windows용 C++ 빌드 도구가 필요합니다. PowerShell에서 실행합니다.

```powershell
cargo run --release -- 파일.xlsx
cargo test
```

창 없이 변환할 수도 있습니다.

```powershell
onesheet.exe --convert 입력.csv 출력.xlsx
```

## 라이선스

[Apache-2.0](LICENSE)
