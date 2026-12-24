# Ableton Radial Suite (Prototype v0.1.0)

Ableton Live용 크로스플랫폼(Windows / macOS) 원형 플러그인 메뉴 & `Esc` 플러그인 창 닫기 유틸리티 뼈대입니다.

## 포함된 기능 (MVP)
1. **원형 플러그인 메뉴**: Ableton Live가 활성화된 상태에서 **마우스 휠 클릭**(기본값)을 누르면 커서 위치에 반투명 원형 메뉴가 뜹니다. 클릭 시 Ableton 브라우저 검색(`Ctrl/Cmd+F` → 입력 → `Down` → `Enter`)으로 플러그인을 즉시 로드합니다.
2. **`Esc`로 플러그인 창 닫기**: Ableton의 VST/AU 플러그인 창에 포커스가 있을 때 `Esc`를 누르면 해당 플러그인 창만 닫힙니다.
3. **`config.json` 커스터마이징**: OS 설정 폴더에 자동 생성되는 `config.json`에서 플러그인 목록, 색상, 트리거(`middle_click` 또는 `alt_right_click`), 검색 딜레이를 자유롭게 수정할 수 있습니다.

## 설정 파일 위치
- **Windows**: `%APPDATA%\ableton-radial-suite\config.json`
- **macOS**: `~/Library/Application Support/ableton-radial-suite/config.json`

## 로컬 실행 방법
1. [Node.js](https://nodejs.org/)와 [Rust](https://rustup.rs/)가 설치되어 있어야 합니다.
2. 터미널에서 프로젝트 폴더로 이동 후 실행:
```bash
npm install
npm run dev
```

## Windows(.exe) & macOS(.dmg) 자동 빌드 (배포용)
이 폴더를 GitHub 레포지토리에 올린 뒤, `Actions` 탭에서 **Build Windows & macOS** 워크플로우를 수동 실행(`Run workflow`)하거나 `v0.1.0` 태그를 푸시하면 Windows 설치 파일과 macOS Universal `.dmg`가 Releases에 자동 생성됩니다.

## macOS 권한 안내
macOS에서는 최초 실행 시 `시스템 설정 → 개인정보 보호 및 보안 → 손쉬운 사용(Accessibility)`에 앱을 추가해야 전역 마우스/키보드 감지와 창 닫기가 작동합니다.
