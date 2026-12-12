# OneSheet

English · [한국어](README.ko-KR.md)

A spreadsheet app for Windows, built with Rust and [GPUI](https://github.com/zed-industries/zed). It supports **xlsx and csv** files. The interface is in Korean.

> ⚠️ **Early development.** Compatibility of saved files with Microsoft Excel has not been verified yet. Use copies of important files.

## Features

- Grid editing: Korean input, range selection, jump to the end of data, copy, cut, paste, undo
- Formulas and recalculation ([IronCalc](https://github.com/ironcalc/IronCalc) engine)
- Formatting display: font style and color, fill, borders, alignment, number formats, merged cells, frozen panes, sheet tabs
- xlsx saving: rewrites only changed cells and leaves charts, images and other content as in the original.
- Fill color: set or clear the color of selected cells. Saved to xlsx, not to csv.
- Printing (`Ctrl`+`P`): preview in the Windows print dialog. Prints the current sheet, shrinking a slightly wide table to fit one page width. Like Excel's default, gridlines are not printed.
- csv: reads UTF-8 and CP949 and saves in the same encoding. Unedited values (`007`, `1.50`) stay exactly as written, and values that look like formulas are not executed.
- The original is kept as `.bak` before it is first overwritten.
- Touchscreen: drag scrolls, tap selects a cell, double tap edits it, long press and drag selects a range. When the last input was touch, buttons grow and a "Keyboard" (Windows touch keyboard) button appears. Works through `patches/gpui_windows`, which adds touch input to GPUI's Windows layer; scrolling was checked with injected touch.

## Not yet supported

- Changing formatting other than fill color, inserting and deleting rows and columns, resizing, adding and renaming sheets
- Sorting and filtering, displaying and printing charts
- xlsx print settings such as print area and margins are not used.
- New array formulas that spill over several cells cannot be saved to xlsx.
- Merged cells paste values only. A single copied cell is not repeated across a larger range.
- Pasted cell links are not saved to xlsx.
- Text is always shown in Malgun Gothic, and wrapped text is not displayed.
- Opening saved files in Microsoft Excel has not been checked yet.

## Download

Get it from the [Nightly build](https://github.com/onecu-21/onesheet/releases/tag/nightly), a development version built from the latest code every night. (Windows 11 x64)

| File | Purpose |
|---|---|
| `onesheet-nightly-windows-x64.msi` | Installer. Installs for the current user only; no administrator rights needed. Creates Start menu and desktop shortcuts and registers `.xlsx` and `.csv` in the "Default apps" list. If the "Use as default app" checkbox on the install screen (on by default) stays checked, onesheet becomes the default for extensions no other program has claimed; if you have already chosen a default app, change it in Windows Settings (on first install, that screen is opened for you). If already installed, it closes the running app and updates to the new version. |
| `onesheet-nightly-windows-x64.exe` | Run without installing |
| `onesheet-nightly-windows-x64.zip` | Executable and licenses |

The builds are not code-signed, so SmartScreen may warn, and PCs with Smart App Control on may block them. Licenses of external libraries are in `THIRD-PARTY-LICENSES.txt`.

## Build

Needs Rust (version from `rust-toolchain.toml`) and the C++ build tools for Windows. Run in PowerShell.

```powershell
cargo run --release -- file.xlsx
cargo test
```

It can also convert without opening a window.

```powershell
onesheet.exe --convert input.csv output.xlsx
onesheet.exe --print-to-pdf input.xlsx output.pdf
```

## License

[Apache-2.0](LICENSE)
