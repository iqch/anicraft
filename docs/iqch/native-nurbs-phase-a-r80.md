> **Historical R80 NURBS phase note.** Later R81–R172 work supersedes parts of the original implementation and limitations described here; do not treat it as the current AniCraft model or integration requirement.

# AniCraft R80: Phase A — нативные NURBS в документе

## Готово в исходниках (не подтверждено Cargo)

- В `anicraft-doc` введён единый авторский контейнер `native_objects` с устойчивым ID, владельцем `Symbol`/`Layer` (сцена или определение символа), непрозрачным исходным `CurveFile`, видимостью, локальным transform, opacity и порядком относительно Timeline.
- Импорт через команду `native.import_curve_file`; `curve_file` принимается как JSON-объект или JSON-строка, либо используется `path` на локальный файл. JSON полностью встраивается в `.anicraft`, включая authored RGB прозрачных точек и authored Debris. Перехода к Bézier нет.
- `native.list`, `native.get`, `native.set`, `native.remove`. Все команды работают через `Session::execute` и штатную историю Undo/Redo. Для `set` доступны имя, видимость и opacity; сложную анимацию и обработку геометрии на первом этапе не симулируем.
- Новый envelope `.anicraft` **v5** применяется только при наличии native-объектов. Документы без них сохраняют прежнюю версию. Документ с native-объектами в envelope ниже v5 отвергается; битые владельцы отвергаются при чтении/записи.
- Копирование символов, слоёв, сцен переносит native объекты с новыми ID. Удаление владельца удаляет связанные записи и участвует в Undo. Удаление слоя/сцены с native-only содержимым требует подтверждения.
- Данные разрешено импортировать только в **слои верхнего уровня** существующих Timeline (включая слои Library Symbol) или в определение Symbol как целое. Владение внутренними слоями ElementKind::Group пока намеренно запрещено, поскольку операция Ungroup ещё не согласована с жизненным циклом native-сущностей. LayerKind::Folder как владелец допустим.

## Форматы команд

Встроенный JSON (ID владельца уже известен):

```json
{"symbol": 123, "name": "Colored Curves", "curve_file": {"format":"craft-nurbs-curve","version":1,"root":1,"curves":[...],"debris":[...]}}
```

Файловый импорт:

```json
{"layer": 15, "name": "Imported NURBS", "path": "C:\\assets\\curve.json"}
```

Запуск через универсальный реестр команд, например `Session::execute("native.import_curve_file", params)`. JSON с `[...]` выше — только форма API, **не валидный исполнимый пример геометрии**.

## Безопасность и проверка

- Проверяется структура `format/version/root/curves/debris`, уникальность основных IDs, ссылки на source/base и ограничение 8 MiB/CurveFile; лимит 1024 импортированных объектов/документ.
- Включены unit tests на round-trip, невидимый RGB при Alpha=0, отклонение порченых ссылок, Undo/Redo, копирование и удаление владельцев, защиту envelope v5.
- **Не выполнены**: `cargo check`, `cargo test`, запуск GUI, проверка настоящих CN.007-файлов в типизированном Craft NURBS. Эти проверки обязательно выполнить в Windows и исправить выявленные errors/warnings перед merge.
- Текущая проверка только **структурная**: это не `craft_nurbs::CurveFile::validate` и не доказательство геометрической корректности imported CN.007. Недействительный NURBS, который удовлетворяет структуре, может быть сохранён; при переходе к Stage/render нужен обязательный typed adapter.

## Не входит в R80

**На Stage импортированные объекты НЕ отображаются**, не выводятся в экспорт и не снабжены отдельной UI-панелью; в рамках R80 это осознанно **контейнер и headless-команды**, не визуальный импорт. Также ещё не готовы bone anchors, frame-based dynamic tracks, Debris evaluation, raster-on-path, regions, conversions, geometry routing и редактор кривых. Нельзя публиковать R80 как законченную поддержку NURBS.

Полный контракт и последовательность этапов: `docs/iqch/checkpoint-anicraft-native-nurbs-implementation-20261202_0248.md`. Далее — Stage B, typed Craft NURBS adapter и отображение/экспорт; **полноценный редактор всегда последним**.
