# ASUS NumberPad для Zenbook 14 UX3405CA и UX325JA

Драйвер пользовательского пространства на Rust для Fedora и GNOME Wayland. Модель ноутбука определяется автоматически. Управляет штатной подсветкой тачпадов PixArt `ASUP1415` (`093A:300C`, UX3405CA) и ELAN `ASUE140A` (`04F3:3134`, UX325JA) через HID. Передаёт цифровой ввод через виртуальную клавиатуру Linux (`uinput`).

## Установка

Распакуй архив и из его каталога запусти в обычном терминале GNOME:

```bash
./packaging/install.sh
```

Скрипт установит готовый бинарник для Fedora x86-64, правило udev и пользовательскую службу systemd. Пароль администратора нужен для установки файлов. Сама служба работает от пользователя и запускается при входе в графический сеанс.

## Использование

- Подержи палец на значке в правом верхнем углу около секунды. Вся сетка плавно загорится до выбранной яркости примерно за 0,4 секунды. Повтори удержание для выключения.
- Лёгкий тап вводит цифру или оператор. Свайп двигает указатель. Два пальца прокручивают, физическое нажатие работает как клик.
- Тап по значку в левом верхнем углу меняет яркость подсветки.
- Коды цифр рассчитаны на стандартные раскладки `us` и `ru` и не требуют включать Num Lock.

Под стеклом есть готовый рисунок цифр и операторов. Контроллер позволяет менять общую яркость сетки. Если изменить в коде назначение сенсорной зоны, знак под стеклом останется прежним.

Для UX325JA рисунок клавиш и отступы сетки те же, что у UX3405CA: обе модели в asus-numberpad-driver используют раскладку `up5401ea`. На устройстве эти границы не вымерялись. Если клавиша срабатывает со смещением, поправь их в `Layout::zone_at` в `src/gesture.rs`.

## Проверка, остановка и сборка

```bash
/usr/local/bin/zenbook-numberpad --check
journalctl --user -u zenbook-numberpad.service -n 40 --no-pager
systemctl --user disable --now zenbook-numberpad.service
```

При ручной сборке понадобится Rust 1.88 или новее:

```bash
cargo test --locked
cargo build --release --locked
./packaging/install.sh target/release/zenbook-numberpad
```

Для удаления после остановки службы удали `/usr/local/bin/zenbook-numberpad`, `/etc/systemd/user/zenbook-numberpad.service` и `/etc/udev/rules.d/70-zenbook-numberpad.rules` через `sudo`. Перезагрузка уберёт выданные udev разрешения.

## Источники и лицензия

Команда подсветки и границы клавиш основаны на исследованиях контроллера PixArt из [lordyoyi/zenbook-numberpad](https://github.com/lordyoyi/zenbook-numberpad/tree/b908208e6c236baa528c429a288b903f83f81bf9). Тачпад и раскладка `up5401ea` для UX325JA взяты из [asus-numberpad-driver](https://github.com/asus-linux-drivers/asus-numberpad-driver). Лицензия GPL-2.0-only.
