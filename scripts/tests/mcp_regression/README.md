# R76: MCP + Python API regression

Распаковать исходную дельту R76 поверх R75, затем этот пакет в корень AniCraft. Тестовый пакет не содержит замен исходников. Сначала собрать desktop штатным `scripts\build\build.cmd`. Сборка CLI отдельно после разрешения зависимостей CORE-R22 и сборки desktop:

```bat
cargo build --release --locked -p anicraft-cli --jobs 4 --target-dir target\_cargo_cache
```

Новый CLI используется прямо из кэша, не заменяя старый опубликованный CLI. Команды ниже выполнять из корня репозитория. При необходимости `--cli` задаёт другой путь к актуальному CLI. Python 3.14, сторонние модули не нужны.

## 1. Headless

```bat
C:\Python\3.14.6\python.exe scripts\tests\mcp_regression\run_mcp_regression.py --mode headless
```

Запускается новый отдельный MCP-процесс через stdio. Проверяет discovery, адреса и ревизии, сцены, слои, группы, ключи, вложенные объекты, MB, все обнаруженные WGSL manifests и параметры, Context, undo/redo, метаданные, шаблоны, референсы, сохранение/копии и повторное открытие, ограничения корней чтения/записи, совместимость старых вызовов. Headless не имеет GUI, старый ID при замене документа должен перестать работать. Не проверяет растровый результат FX. При отсутствии WGSL manifests отчёт содержит явный SKIP, не PASS.

## 2. Live

Запустить **новую** desktop-сборку с `ANICRAFT_CONTROL_PORT=9878` (установить в среде запуска до запуска приложения, либо `--control 9878`). Открыть один сохранённый документ (можно специально создать пустой и сохранить в отдельное место), не оставлять стартовый placeholder. Закрыть модальные диалоги и FX-редакторы, остановить playback. Во время теста не работать в приложении. Обычная авторизация bridge через `control.json` или существующую настройку токена; не нужно посылать токен в отчёте. Если включён portable-профиль, bridge должен находить его `control.json` или получить токен штатным способом. Запустить:

```bat
C:\Python\3.14.6\python.exe scripts\tests\mcp_regression\run_mcp_regression.py --mode live --bridge 9878
```

В дополнение к headless операциям проверяются несколько документов, адресное редактирование/undo/redo неактивной вкладки, запрет закрывать dirty-документ, восстановление прежней вкладки и сохранность исходных вкладок. На успехе закрываются только чистые созданные тестом вкладки; на ошибке тест оставляет их для диагностики. Тест не переключает права на чужие файлы и не повторяет запись после тайм-аута. Может добавлять тестовые документы в Recent. Два режима проверять независимо.

## 3. Python (встроенный, в desktop)

В комплекте прежний набор R74 и отдельный R75 FX. Вставить в консоль и Run каждый отдельно:

```python
exec(compile(open(r'C:\Users\papoi\Documents\GitHub\anicraft\scripts\tests\regression\run_python_api_regression.py', encoding='utf-8').read(), 'run_python_api_regression.py', 'exec'))
```

```python
exec(compile(open(r'C:\Users\papoi\Documents\GitHub\anicraft\scripts\tests\python_effects_api.py', encoding='utf-8').read(), 'python_effects_api.py', 'exec'))
```

```python
exec(compile(open(r'C:\Users\papoi\Documents\GitHub\anicraft\scripts\tests\regression\python_async_api.py', encoding='utf-8').read(), 'python_async_api.py', 'exec'))
```

Ручные проверки консоли/PySide и рендера — в `scripts/tests/regression/README.md`. Они не входят в автоматические MCP-проверки.

## 4. Отчёты

Каждый MCP-прогон выводит `RESULT_ZIP=` с полным путём в `scripts\build\reports`. При отказе также формируются `result.json`, `console.log`, `stderr.log`, JSONL-протокол и созданные файлы; при фатальной ошибке оставшиеся проверки не выполняются. Не публиковать сырые отчёты без удаления локальных путей и данных документов. Пришли два MCP ZIP и Python ZIP (R74 общий, R75 effects, async). Никакой commit/push тесты не делают.

## 5. Дополнительная проверка Rust

```bat
cargo test --locked -p anicraft-cli --lib --jobs 8 addressed_objects_share_revision_and_engine_undo
```

Desktop unit-test `addressed_edits_restore_active_tab_and_stale_handles_fail` находится в `src/object_service.rs`. Его можно прогнать стандартной конфигурацией desktop-тестов. Полный workspace не требуется для первого прогона; реальные Python/MCP smoke tests не заменяют его.
