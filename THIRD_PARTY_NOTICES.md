# Third-party notices

## Inter (`src-tauri/fonts/Inter-Regular.ttf`)

- Source: https://github.com/rsms/inter, taken from `@fontsource/inter` 5.3.2 (Latin, Latin Extended,
  Greek and Cyrillic parts merged; hinting and layout tables removed)
- Copyright 2016 The Inter Project Authors
- License: SIL Open Font License 1.1, see `src-tauri/fonts/OFL.txt`
- Used for: text the user places on pages. Exported PDFs that contain such text embed the font.

## OCR models

PDF Smithy downloads these models at runtime, on first use. They are not part of this
repository or of the release bundles.

## ocrs text detection and recognition models

- Source: https://github.com/robertknight/ocrs (models hosted by the ocrs project)
- Used for: text-line detection (all languages) and English recognition

## PaddleOCR PP-OCRv5 Latin recognition model (`latin_PP-OCRv5_mobile_rec`)

- Original: PaddlePaddle / PaddleOCR, https://github.com/PaddlePaddle/PaddleOCR
- ONNX conversion: https://huggingface.co/monkt/paddleocr-onnx
  (revision `7b02d0a30a07ba2b92ad1ff5a8941ae2c633de65`, `languages/latin/rec.onnx`, `dict.txt`)
- License: Apache License 2.0, https://www.apache.org/licenses/LICENSE-2.0
- Used for: "Deutsch + Latin" OCR recognition
