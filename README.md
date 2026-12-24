# sensor-prototype-2027

2027年度機体向けのセンサー試作。高度・姿勢・迎え角に関わる信号を同じ時間軸で比較し、記録した値と除外候補を分けて検証する。

**現在使えるもの**は、PC用の[波形ビューア](viewer/index.html)、Rustの[ログ形式と変換処理](sensor-core/src/lib.rs)、模擬ログ生成ツール。以下のXIAO ESP32C3の配線とファームウェアは設計案。実機での6機種同時取得、SDカードへの書き込み、別マイコンとの時刻同期は未実装。

## PCでグラフを見る

1. リポジトリをダウンロードして展開し、`viewer/index.html` をブラウザで開く。`viewer` フォルダーのファイルは一緒に置く。ブラウザ内で処理し、サーバーへのアップロードは行わない。
2. 「ログを開く」からSDカードの `.s27` ファイルを選ぶ。ドラッグ＆ドロップにも対応。実測ログがなくても「模擬データで試す」で操作できる。[TSD20試験機](https://github.com/tokutori/tsd_test_esp)のWeb画面で保存したCSVと、USB版の `seq,time_us,raw_mm,status` 形式も読める。
3. 左の信号一覧から比較対象を選ぶ。時間幅と表示位置を変え、グラフをクリックすると各信号の近い時刻の値が出る。「最大化」は1波形、「全画面」は画面全体に作用する。「表示設定」でUI倍率と点の大きさを変えられる。
4. 表示区間または全期間を指定し、「CSV保存」で選択中の信号を出力する。原本の `.s27` はそのまま保管する。CSVは解析用で、同期イベントや時刻の取得方法を含む原本の全情報は保持しない。

![PC用ビューアで模擬ログを比較する例](docs/viewer.png)

### TSD20の読み方

「全範囲」では上限の20,000 mmも描画する。50,000は範囲外コードであり、50 mの測距を表さない。読取失敗時は数値を補わずに赤い帯で示す。「除外候補」をオンにすると上限、範囲外、急変などを下段に表示する。判定は元のプロットや集計対象を書き換えない。

| 表示区間の指標 | 計算方法 |
|---|---|
| 全読取 | 20,000と範囲外コードを含む、数値が返った件数 ÷ 表示秒数 |
| 20 m除外 | 全読取の対象から20,000だけを除いた件数 ÷ 表示秒数 |
| 有効率 | 正常応答かつ50～19,999 mmの件数 ÷ 全読取の対象件数 |

有効率は実際の高さとの一致を示す指標ではない。例えば3.5 mの試験では基準距離との誤差、連続して測れない時間、傾きや水面の状態も確認する。I²Cの読取回数だけからセンサー内部で新しく測定された回数を確定できない。

## 取得時刻を残す

各レコードに起動を基準とする取得時刻 `time_us`、センサー別連番 `seq`、状態 `status`、時刻の取得方法、測定値を格納する。単位はµs。時刻の分解能と同期精度は別々に検証する。

- 読取開始時、信号のエッジを検出した時、FIFOからサンプル時刻を復元した時を区別する。SD書き込みは後からまとめて行い、記録済みの時刻を保持する。
- 別マイコンから届くSYNCパルスのローカル時刻を記録し、I²Cで受け取る同期番号と対応付ける。基準側にUTCがある場合だけ同じ瞬間のUnix時刻を記録する。パルス単独では日付を特定できない。
- ビューアは最初の有効な同期点の差分からUTCを概算する。差分が1 msを超えて変化したときは警告する。時計のドリフト補正は未実装。UTCがないログは経過時間で比較する。再起動したらファイルを分ける。

[バイナリ形式とCSV仕様](docs/log-format.md)

## ファームウェア構成案

当面の対象は Seeed Studio XIAO ESP32C3。無線を使用せず、Bare-metal Rust（`#![no_std]`、`riscv32imc-unknown-none-elf`）とEmbassyで動かす。ボード固有の設定と共通ロジックを分離し、[開発方針](https://zenn.dev/bem130/articles/1b352797de94e7)に沿って共通処理をPCでもテストする。

| 部分 | 役割 |
|---|---|
| `sensor-core/` | 現在は時刻・状態・センサー値の型とログのエンコード・デコード。ヒープと外部依存なし |
| ESP32-C3起動処理（予定） | `esp-hal` でピン・クロック・タイマーを初期化し、[EmbassyのRISC-V Executor](https://docs.embassy.dev/embassy-executor/0.10.0/riscv32/struct.Executor.html) を起動。RTOSを使わない構成の起動・割り込み復帰を実機検証する |
| 計測タスク（予定） | ハードウェアタイマーを基準に読取期限を決める。I²Cの利用順序とタイムアウトを管理し、SPIではIMUのFIFO回収を優先する |
| 記録タスク（予定） | 固定容量のキューから複数件をまとめてSDへ転送する。書込停滞時の欠落件数と連番を追えるようにする |
| `viewer/` | PC側のオフライン解析。計測の実行やSDへの書き込みには関与しない |

`embassy-time` を使う場合はESP32-C3用の時間ドライバーが必要。初期試作ではHALの非同期タイマーと単調時計を使う案を優先する。通常の非同期処理だけでは周期や応答時間を保証できない。

### センサーの役割と試験条件

| センサー | 測るもの | 接続 | 初期試験の目安 |
|---|---|---|---|
| [TSD20](https://digi-electronics.oss-us-west-1.aliyuncs.com/pdf/33359/TSD20-datasheet.pdf#page=8) | 赤外線ToFによる対象までの距離 | I²C `0x52` | 読取200 Hz |
| [MB1240](https://maxbotix.com/products/mb1240) | 超音波による対象までの距離 | PW入力 | 10 Hz |
| [DPS310](https://www.infineon.com/assets/row/public/documents/24/49/infineon-dps310-datasheet-en.pdf?fileId=5546d462576f34750157750826c42242) | 気圧・温度 | I²C `0x77` | 高精度設定で各8 Hzから |
| [AS5600](https://cdn.sparkfun.com/assets/f/a/b/b/a/AS5600_Datasheet.pdf) | 風見の磁石の角度 | I²C `0x36` | 読取1 kHzから |
| [MPU-6050](https://invensense.tdk.com/wp-content/uploads/2015/02/MPU-6000-Register-Map.pdf#page=12) | 3軸加速度・3軸角速度 | I²C `0x68` | 1 kHz |
| [ICM-45688-P](https://docs.zephyrproject.org/latest/build/dts/api/bindings/sensor/invensense%2Cicm45688p-spi.html) | 3軸加速度・3軸角速度 | SPI＋FIFO | 低レートから段階的に引き上げる |

距離計2機種とIMU2機種のデータは独立に残す。精度や欠測傾向を比較するまで自動で統合・切り替えはしない。距離から鉛直高度への換算には姿勢と取付方向、気圧高度には基準気圧、迎え角には風見の零点と取付角が必要。IMUの生値から姿勢角を推定する処理は別途必要になる。

## 回路図とピン割り付け（試作案）

下図は信号とプルアップを示す。電源容量、デカップリング、保護回路、レベル変換器、SPKドライバーの定数は現物に合わせて決める。**通電前にモジュールの型番、端子番号、電源電圧、I/O許容電圧を確認する。** XIAO側の信号は3.3 V系、GNDは共通。5 V出力を直結しない。

| XIAO | GPIO | 割当 |
|---|---:|---|
| D0 | 2 | SDのCS。リセット時High |
| D1 | 3 | MB1240のPW入力 |
| D2 | 4 | SPI SCK |
| D3 | 5 | SPI MISO |
| D4 | 6 | I²C SDA |
| D5 | 7 | I²C SCL |
| D6 | 21 | SPK用PWM。UART0 TXと兼用 |
| D7 | 20 | 別マイコンからのSYNC入力。UART0 RXと兼用 |
| D8 | 8 | ICMのCS。リセット時High |
| D9 | 9 | BOOTボタン専用。起動中は解放 |
| D10 | 10 | SPI MOSI |

[Seeedの端子表](https://wiki.seeedstudio.com/XIAO_ESP32C3_Getting_Started/)と[Espressifの起動条件](https://docs.espressif.com/projects/esp-hardware-design-guidelines/en/latest/esp32c3/schematic-checklist.html)を参照。GPIO2・8・9は起動に影響する。標準のSPIピン配置を変更して使う。USBのGPIO18・19は予約する。旧試験機のD0～D2のADC計測と同時には使えない。全機能を載せると予備ピンは残らない。

### I²Cと別マイコン

![I²C配線図](docs/i2c.svg)

400 kHzのバスを共有する。XIAOがコントローラー、別マイコンはターゲット（仮アドレス `0x42`）。各基板の既設抵抗を含む合成抵抗と配線容量を確認する。TSD20はI²Cモードを使用。線色はケーブルにより異なるため、[コネクタ図](https://positive-inno.com/wp-content/uploads/2025/09/TSD20-Catalogue-EN.pdf)で1番の位置を確認する。通電中はレンズをのぞき込まない。

### SPIとmicroSD

![SPI配線図](docs/spi.svg)

カードスロットは秋月電子の [AE-MICRO-SD-DIP](https://akizukidenshi.com/goodsaffix/K-5488_AE-MICRO-SD-DIP.pdf) を仮定。ICMモジュールの電圧と端子は未確定。両CSをHighにした後、IMUとの通信を始める前にSDカードをSPIモードにする。[SPIバス共有の初期化手順](https://docs.espressif.com/projects/esp-idf/en/stable/esp32c3/api-reference/peripherals/sdspi_share.html)と[SDのプルアップ要件](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/peripherals/sd_pullup_requirements.html)を参照。

IMUの割り込み専用線は割り当てず、FIFOを定期的に読み出す。SDがバスを占有する間はIMUのFIFOも消費するため、RAMの記録キューと別にFIFOあふれを検証する。書込時間の最大値と連番欠落を記録し、実用レートを決める。

### 超音波、音、同期信号

```text
MB1240  6 V+ ── 3.3 V      7 GND ── GND
        2 PW ──────────────────────→ D1  GPIO3
別マイコン SYNC（3.3 V）────────────→ D7  GPIO20
別マイコン GND ───────────────────── GND
D6 GPIO21 ── PWM ──→ 起動時ミュート付きドライバー ──→ SPK
```

[MB1240のPW出力](https://cdn.shopify.com/s/files/1/0550/8091/0899/files/PD11840l-XL-MaxSonar-EZ_Datasheet-_website_1.pdf?v=1679586742#page=2)は58 µs/cm。連続測距では4番RXを開放する。GPIO20は入力初期化後に同期を受け付ける。GPIO21は起動ログが出るため、ソフトでの消音だけに依存しない。スピーカーの種類と駆動回路は未決定。

## 開発と検証

Rust stableを使う。次のコマンドはリポジトリ直下で実行する。最後の2行はPC用で、Node.jsとRustを使用する。

```powershell
rustup target add riscv32imc-unknown-none-elf
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --locked
cargo build --locked --target riscv32imc-unknown-none-elf
node --test tests/log.test.cjs
cargo run --locked --example sample -- target/sample.s27
```

最後のコマンドは5秒間の模擬ログを生成する。出力先に同名ファイルがある場合は別名を指定する。RISC-V向けのビルド対象は共通ライブラリで、現時点で基板に書き込めるファームは含まない。

ビューアは [Klee One](https://github.com/google/fonts/tree/main/ofl/kleeone) のサブセットを使用。[SIL Open Font License 1.1](viewer/OFL.txt) を同梱する。
