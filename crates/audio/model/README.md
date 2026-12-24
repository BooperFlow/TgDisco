# DeepFilterNet3

Нейросеть, которая отделяет голос от шума. Веса взяты без изменений из
[DeepFilterNet](https://github.com/Rikorose/DeepFilterNet) (`models/DeepFilterNet3_onnx.tar.gz`),
автор — Hendrik Schröter. Лицензия — MIT или Apache-2.0, здесь используется MIT:
[LICENSE-MIT](LICENSE-MIT).

Обработка звука вокруг сети — в `../src/deep_filter.rs`, она повторяет `libDF` из того же
проекта.
