# sensor-prototype-2027

2027年度機体向けのセンサー試作。高度・姿勢・迎え角に関わる信号を同じ時間軸で比較し、記録した値と除外候補を分けて検証する。

XIAO ESP32C3向けの[試作ファームウェア](firmware/src/main.rs)、[共通ログ形式](sensor-core/src/lib.rs)、[PC用ビューア](viewer/index.html)を含む。6機種のデータを取得し、時刻と状態を付けてmicroSDに保存する。実機での同時取得レート、SDの連続書き込み、同期精度は未検証。

## XIAO ESP32C3で試す

Rust stableとespflashを使用する。リポジトリ直下で初回に次を実行する。

```powershell
rustup target add --toolchain stable riscv32imc-unknown-none-elf
cargo +stable install espflash --locked
```

下の配線図を確認する。SDに記録する場合はMBRの第1パーティションがFAT16またはFAT32のカードを、電源投入前に挿す。exFATには対応しない。最初はテスト用カードを使う。

**USBで波形を見ながら全期間のCSVを保存する場合は、ここから[USBライブの手順](#usbで全センサーをライブ表示する)へ進む。** 下表のファームウェアを先に書き込む必要はない。SDカードがなくてもUSBライブを使える。

### SD単体での記録とシリアルモニター

1. USBで接続し、下表から1つ選んで書き込む。書き込み後はUSBシリアルモニターが開く。書き込みモードに入れない場合はB（BOOT）を押したままR（RESET）を押して放し、Bを放して再実行する。
2. 起動すると計測を開始する。`[sd] created LOG00001.S27` で記録開始を確認する。起動ごとに新しいファイルを作る。SDの初期化や書き込みに失敗した場合は `sd=false` でUSBへの診断出力を続ける。カードの再検出には再起動が必要。
3. **記録停止はBを0.5秒以上長押し**する。キューを空にしてファイルを閉じる。`[stop] SD closed` または終了音2回を確認し、電源を切ってからカードを抜く。記録中の電源断でデータが失われる可能性がある。Bを放してRを押すと次の記録を始める。
4. カードをPCで読み、ルートの `LOGxxxxx.S27` をビューアで開く。

| 目的 | コマンド |
|---|---|
| ビルドのみ | `cargo +stable c3` |
| 外部センサーなしでSDとビューアを試す | `cargo +stable flash-c3 --features demo` |
| 実測する | `cargo +stable flash-c3` |
| 時刻同期を完全に止めて実測する | `cargo +stable flash-c3 --features no-sync` |
| 時刻同期なしのデモを試す | `cargo +stable flash-c3 --features demo,no-sync` |
| 実測とTSD20のUSB CSV出力 | `cargo +stable flash-c3 --features usb-csv` |
| 実測と別マイコンからのUTC取得 | `cargo +stable flash-c3 --features sync-utc` |

デモ版は6機種の波形と仮の同期信号を生成し、5秒ごとに20,000 mm、範囲外、通信失敗などを混ぜる。起動表示は `Demo`、ファイルの先頭は `S27DEMO1`。日時も模擬値。実測版でセンサーを外しても模擬値には切り替わらない。デモ版では `sync-utc` と `usb-csv` を無効にする。

`no-sync` はGPIO20の同期入力と外部UTCの読み出しを無効にし、模擬データを含めてSYNCレコードを出力しない。`sync-utc` と同時に指定すると `no-sync` が優先される。各センサーの起動からの経過時間（µs）と連番はそのまま記録する。起動時に `SYNC disabled` と表示する。

### USBで全センサーをライブ表示する

PCに[uv](https://docs.astral.sh/uv/)を導入し、データ通信対応のUSBケーブルでXIAOを1台接続する。シリアルモニターと旧TSD20のUSB画面を閉じる。以下はリポジトリ直下のPowerShellで実行する。

**初回とファームウェア変更時**に、外部時刻同期を無効にした実測版を書き込む。

```powershell
cargo +stable c3 --features usb-live,no-sync
if ($LASTEXITCODE -eq 0) { espflash flash --chip esp32c3 --after watchdog-reset target/riscv32imc-unknown-none-elf/release/sensor-esp32c3 }
```

**計測時**は書き込み完了後にPC側のサーバーを起動し、ターミナルを開いたままにする。

```powershell
uv run tools/usb_live.py
```

[USBライブ画面](http://127.0.0.1:8768/#live)を開く。uvが初回にPythonの依存パッケージを取得する。複数のESP32があるときは `uv run tools/usb_live.py --port COM5` のように指定する。USBを開くのはライブ画面の接続中のみ。再書き込みの前には全タブで「USB 切断」を押す。

- USBライブは受信した全信号を初期表示する。6機種すべての記録が届くと17信号になる。左のチェックで個別に表示を切り替えられる。ファイルを開いた場合は従来どおり先頭3信号とTSD20を初期表示する。
- 標準の表示幅は2秒。画面には直近約30秒を保持し、約33 msごとに描画を更新する。グラフを押すと一時停止して値を読める。受信は続き、「最新に戻る」で追従を再開する。
- **全データCSV保存**はそのタブのUSBライブ開始から保存要求をPCが受けた時点までの全受信レコードを出力する。非表示の信号、エラー、同期イベント、表示を一時停止した期間も含む。再度保存すると同じセッションの先頭から出力する。画面の描画が追いつかない場合にも、PCで正常に受信したデータを残す。
- 全件の記録にはタブごとにPCの一時ファイルを使う。6機種で毎秒3,019件の場合は約576 MB/時。USB切断後も同じ画面から保存できる。ページの再読み込み、別ログの読み込み、次のライブ開始、サーバー終了の前に保存する。一時ファイルはサーバー終了時に削除する。
- `pc_received_at` はPCの受信日時（タイムゾーン付き）、`pc_received_unix_us` は同じ時刻のUnixマイクロ秒。同じUSB読み取りで届いた点は同じ受信日時を持つ。細かい取得間隔はESP32の `time_us` で比較する。
- SDカードが使えるときは並行して記録する。停止時は基板のBを長押しして「SD 保存完了」を確認する。「一時停止」と「USB 切断」はSD記録を停止しない。
- `usb-live` は6機種の取得結果を最大30件または約10 ms単位で送る。上部の「USB 欠落」は受信フレームの連番の飛びを数える。センサーの読取エラーやRAMのキューあふれは別に発生し得る。SDの書込時間やUSBの混雑で更新は遅れる場合がある。
- センサーなしで動作を試す場合はビルドに `--features usb-live,demo,no-sync` を指定する。模擬データには画面とCSVに印が付く。`usb-live` と `usb-csv` を併用した場合はバイナリのライブ送信を優先する。

### USBで取得状況を確認する

約1秒ごとに出す配列の順序は TSD20、MB1240、DPS310、AS5600、MPU-6050、ICM-45688-P、SYNC。未接続のPWとSYNCはエッジが届くまで0 Hzになる。

- `Hz` は記録側が処理した正常レコードの毎秒換算値。`errors` は範囲外などを含むエラー数、`missed` は連番の欠落数。集計間隔はSDの待ち時間で変動する。
- `dropped` は起動からのキューあふれ件数。`sd_max_us` は直近の集計区間で最も長かった書き込み処理時間（µs）。割り込みの実行時間を含む。
- `latest` は直近の正常値を距離mm、距離mm、気圧Pa×100、角度の生値、各IMUのZ加速度の生値の順に示す。未取得の初期値は0。TSD20の `reads`、`without20m`、`valid` は全読取Hz、20 m除外Hz、有効件数/全読取件数。
- `usb-csv` を有効にするとTSD20の各応答も出力する。1回の起動分のUSB出力をヘッダー `seq,time_us,raw_mm,status` ごと保存すると、診断行を含むままビューアで開ける。

## PCでグラフを見る

1. リポジトリをダウンロードして展開し、`viewer/index.html` をブラウザで開く。`viewer` フォルダーのファイルは一緒に置く。ブラウザ内で処理し、サーバーへのアップロードは行わない。
2. 「ログを開く」からSDカードの `.s27` ファイルを選ぶ。ドラッグ＆ドロップにも対応。実測ログがなくても「模擬データで試す」で操作できる。[TSD20試験機](https://github.com/tokutori/tsd_test_esp)のWeb画面で保存したCSVと、USB版の `seq,time_us,raw_mm,status` 形式も読める。
3. 左の信号一覧から比較対象を選ぶ。時間幅と表示位置を変え、グラフをクリックすると各信号の近い時刻の値が出る。「最大化」は1波形、「全画面」は画面全体に作用する。「表示設定」でUI倍率と点の大きさを変えられる。
4. ファイルからの「CSV保存」は初期設定で全信号・全期間を出力する。選択した信号に絞ることもできる。PC受信時刻のないファイルは該当列を空欄にする。原本の `.s27` はそのまま保管する。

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
- 標準ではGPIO20の立ち上がりを記録する。`sync-utc` で外部時計の読取を追加する。パルスから5 ms以上後にI²Cアドレス `0x42` へ `0x00` を送り、16バイトを読む。先頭4バイトがASCII `S27T`、次の4バイトが0始まりの同期番号（u32）、末尾8バイトがエッジ時のUnix時刻µs（i64）。整数はリトルエンディアン。
- 両側で番号をそろえる。100 ms以内に番号が一致し、UTCが2000年から2099年の範囲なら採用する。読取失敗や番号の不一致はUTC未確定で記録する。外部時計側の送信実装は別途必要。ファイルのFAT日時は1980-01-01固定。
- ビューアは最初の有効な同期点の差分からUTCを概算する。差分が1 msを超えて変化したときは警告する。時計のドリフト補正は未実装。UTCがないログは経過時間で比較する。再起動したらファイルを分ける。

[バイナリ形式とCSV仕様](docs/log-format.md)

## ファームウェア構成

Bare-metal Rust（`#![no_std]`、`riscv32imc-unknown-none-elf`）と[EmbassyのRISC-V Executor](https://docs.embassy.dev/embassy-executor/0.10.0/riscv32/struct.Executor.html)を使う。無線とRTOSは使用しない。[開発方針](https://zenn.dev/bem130/articles/1b352797de94e7)に沿ってボード依存部分を分け、共通処理とドライバーをPCでもテストする。

| 部分 | 役割 |
|---|---|
| [sensor-core](sensor-core/src/lib.rs) | 時刻・状態・センサー値、ログ形式、模擬データ生成 |
| [main.rs](firmware/src/main.rs) | esp-halの初期化、Embassyタスク、SPI共有、記録、診断、停止ボタンと確認音 |
| [inputs.rs](firmware/src/inputs.rs) | 500 µs周期のタイマー割り込みで[I²Cの4機種](firmware/src/i2c.rs)を処理。優先度の高いGPIO割り込みで[PWとSYNC](firmware/src/capture.rs)を取得 |
| [icm.rs](firmware/src/icm.rs) | SPIで[ICMのFIFO](https://github.com/tdk-invn-oss/zephyr.hal_tdk/tree/330218a1f25cd58eab3b81eda7510e73525c2e76/icm456xx)を1回最大8件回収。初回時刻は残件数と公称周期から推定 |
| [storage.rs](firmware/src/storage.rs) | 1,024件のRAMキューから記録タスクが渡すデータを64件ずつ書き、約1秒ごとに未保存分とファイル長を確定。停止時に残りを書いて閉じる |

I²Cは機種ごとに初期化する。設定失敗または読取3回連続失敗で約500 ms待って再試行する。TSD20はID確認後にレーザーを有効にし、停止時に消灯を指示する。通信に失敗すると消灯を確認できない。SDは初期化時400 kHz、通常16 MHz、ICMは4 MHzに設定する。長い書き込み中にはIMUのFIFOやRAMキューがあふれ得る。FIFO内に残った未回収データは停止時の保存対象に含まない。

### センサーの役割と試験条件

| センサー | 測るもの | 接続 | 試作の設定・目標値 |
|---|---|---|---|
| [TSD20](https://digi-electronics.oss-us-west-1.aliyuncs.com/pdf/33359/TSD20-datasheet.pdf#page=8) | 赤外線ToFによる対象までの距離 | I²C `0x52` | 読取200 Hz |
| [MB1240](https://maxbotix.com/products/mb1240) | 超音波による対象までの距離 | PW入力 | 10 Hz |
| [DPS310](https://www.infineon.com/assets/row/public/documents/24/49/infineon-dps310-datasheet-en.pdf?fileId=5546d462576f34750157750826c42242) | 気圧・温度 | I²C `0x77` | 各8 Hz、気圧64倍・温度1倍 |
| [AS5600](https://cdn.sparkfun.com/assets/f/a/b/b/a/AS5600_Datasheet.pdf) | 風見の磁石の角度 | I²C `0x36` | 読取1 kHz |
| [MPU-6050](https://invensense.tdk.com/wp-content/uploads/2015/02/MPU-6000-Register-Map.pdf#page=12) | 3軸加速度・3軸角速度 | I²C `0x68` | 1 kHz、±2 g、±250 °/s |
| [ICM-45688-P](https://docs.zephyrproject.org/latest/build/dts/api/bindings/sensor/invensense%2Cicm45688p-spi.html) | 3軸加速度・3軸角速度 | SPI＋FIFO | 800 Hz、±16 g、±2,000 °/s |

距離計2機種とIMU2機種のデータは独立に残す。精度や欠測傾向を比較するまで自動で統合・切り替えはしない。距離から鉛直高度への換算には姿勢と取付方向、気圧高度には基準気圧、迎え角には風見の零点と取付角が必要。IMUの生値から姿勢角を推定する処理は別途必要になる。

## 回路図とピン割り付け（試作案）

[回路図・部品面・はんだ面をまとめたPDF（A3横、3ページ）](docs/sensor-2027.pdf) ｜ [回路図](docs/sensor-2027-circuit.svg) ｜ [部品面](docs/sensor-2027-front.svg) ｜ [はんだ面](docs/sensor-2027-back.svg)

### ユニバーサル基板の配置と配線（第1案）

**実装・通電は未検証。** J2（DPS310）、J4（MPU-6050）、J6（ICM-45688-P）は母基板側のソケット位置と信号順を示す。直挿しするモジュールの外形、端子数、端子順は未確認。はんだ付け前に各モジュールを仮置きし、隣のコネクタや基板端との干渉を確認する。

2.54 mmピッチの独立ランド基板で、横18穴（1〜18）×縦24穴（A〜X）を使う案。図は拡大表示。実装前に[SD基板の寸法図](https://akizukidenshi.com/goodsaffix/AE-MICRO-SD-DIP_plot.pdf)と現物を照合し、USBケーブルとカードを抜き差しできる位置に仮置きする。基板とソケットの型番は未確定。

1. USB-Cを上にして部品面の左上を `A01` とする。左右に裏返すとはんだ面の右上が `A01`。穴番号は両面共通。
2. 母基板に1列のメスピンソケットを置き、XIAOに7極×2列、SD基板に10極のオスピンを付ける。R3〜R7をSD基板の下に先に取り付ける。SD基板の裏面に抵抗やリードが触れない高さのソケットを選び、C1・C2も隣のソケットと干渉しないか確認する。SD基板はカード挿入口を右に向け、挿抜時に傾かないよう絶縁スペーサーで支える。
3. [TSD20＋SD用の配線表（30本）](docs/sensor-2027-tsd20-sd-wires.csv)または[全配線表（58本）](docs/sensor-2027-wires.csv)に従い、基板内を錫めっき線で配線する。線番号は共通。最初はU1・U2・J1とR1〜R8、C1・C2だけで組める。R1・R2は各2.2 kΩの仮値で、[プルアップ抵抗の選定方法](https://www.ti.com/lit/an/slva689/slva689.pdf)に従い既設抵抗とバス容量を考慮する。省略する場合も同じ穴で配線を中継する。
4. モジュールを外した状態で導通と短絡を調べ、各基板の電圧とSD書き込み時を含む電源容量を確認する。最初は外部同期を切り、`cargo +stable flash-c3 --features no-sync` で試す。

**はんだ面の細線は裸の錫めっき線、黄枠は絶縁チューブを通した錫めっき線。** [裸線だけの図](docs/sensor-2027-bare.svg)を見ながら先に裸線を基板に沿わせ、配線表の穴で曲げる。途中のランドは他の配線に使わない。黄枠の線ははんだ付けする両端だけを露出させ、交差部と他の端子に触れる箇所を絶縁する。全構成ではW13・W14・W16・W20〜W23・W27・W28・W30・W32・W33・W35〜W37・W54・W56・W57の18本、TSD20＋SDではW13・W14・W16・W20・W30・W32・W33・W54・W56の9本が該当する。線径とチューブの外径は未確定。実物で隣のランドとの間隔を確認する。

裏面図では一部の線が交差し、同じ経路を通る区間もある。線の重なりは接続点を示さない。配線表の始点・終点を優先し、チューブを通した線が密集する場所では経路をずらして絶縁を確保する。

| 接続先 | 母基板側の接続案 | 部品面の左端から順に記載 |
|---|---|---|
| J1 TSD20・J3 AS5600 | XH 4極 | GND、3V3、SDA、SCL |
| J2 DPS310・J4 MPU-6050 | ピンソケット4極 | GND、3V3、SDA、SCL |
| J5 MB1240 | XH 3極 | GND、3V3、PW |
| J6 ICM-45688-P | ピンソケット6極 | MISO、SCK、MOSI、IMU_CS、3V3、GND |
| J7 同期元MCU | XH 4極 | SDA、SCL、GND、SYNC |
| J8 外部SPKドライバー入力 | XH 2極 | PWM、GND。スピーカー直結禁止 |

[JST XHの図面](https://www.jst-mfg.com/product/pdf/jpn/XH.pdf)ではピッチが2.50 mmで、穴ピッチの公差は累積不可。4極では2.54 mm基板と両端間で0.12 mmずれる。図の橙色の枠は変換基板を介して接続する母基板側の穴を示す。変換基板の型番・外形・端子順は未確定。J5とJ6の間隔も現物で確認する。

**J1〜J8は母基板の部品面の左端が1番。** [TSD20本体](https://akizukidenshi.com/goodsaffix/TSD20%20user%20manual.pdf#page=3)の端子順とJ1の並びは異なる。J1の1〜4番を本体の6、2、4、3番にそれぞれつなぐ。本体の1、5番は空ける。J7はJ1・J3と同じ4極XHで配列が異なるため、ケーブルとコネクタの両方に用途と1番の印を付ける。

### XIAOのピン割り付け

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
| D9 | 9 | BOOTボタン。起動時は解放、記録中は長押しで停止 |
| D10 | 10 | SPI MOSI |

[Seeedの端子表](https://wiki.seeedstudio.com/XIAO_ESP32C3_Getting_Started/)と[Espressifの起動条件](https://docs.espressif.com/projects/esp-hardware-design-guidelines/en/latest/esp32c3/schematic-checklist.html)を参照。GPIO2・8・9は起動に影響する。標準のSPIピン配置を変更して使う。USBのGPIO18・19は予約する。旧試験機のD0～D2のADC計測と同時には使えない。全機能を載せると予備ピンは残らない。

### I²Cと別マイコン

![I²C配線図](docs/i2c.svg)

400 kHzのバスを共有する。XIAOがコントローラー、別マイコンはターゲット（仮アドレス `0x42`）。各基板の既設抵抗を含む合成抵抗と配線容量を確認する。TSD20はI²Cモードを使用。線色はケーブルにより異なるため、[コネクタ図](https://positive-inno.com/wp-content/uploads/2025/09/TSD20-Catalogue-EN.pdf)で1番の位置を確認する。通電中はレンズをのぞき込まない。

### SPIとmicroSD

![SPI配線図](docs/spi.svg)

カードスロットは秋月電子の [AE-MICRO-SD-DIP](https://akizukidenshi.com/goodsaffix/K-5488_AE-MICRO-SD-DIP.pdf) を仮定。ICMモジュールの電圧と端子は未確定。両CSをHighにした後、IMUとの通信を始める前にSDカードをSPIモードにする。[SPIバス共有の初期化手順](https://docs.espressif.com/projects/esp-idf/en/stable/esp32c3/api-reference/peripherals/sdspi_share.html)と[SDのプルアップ要件](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/peripherals/sd_pullup_requirements.html)を参照。

IMUの割り込み専用線は割り当てず、FIFOを定期的に読み出す。SDがバスを占有する間はIMUのFIFOも消費するため、RAMの記録キューと別にFIFOあふれを検証する。USBで書込時間の最大値と連番欠落を確認し、実用レートを決める。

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

Rust stable、Node.js、uvを使う。次のコマンドはリポジトリ直下で実行する。

```powershell
rustup target add riscv32imc-unknown-none-elf
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --locked
cargo +stable c3
cargo +stable c3 --features demo
cargo +stable c3 --features sync-utc,usb-csv
cargo +stable c3 --features usb-live,no-sync
node --test tests/log.test.cjs tests/live.test.cjs
uv run --with aiohttp --with pyserial python -B tests/usb_live_test.py
cargo run --locked --example sample -- target/sample.s27
```

最後のコマンドは5秒間の模擬ログを生成する。出力先に同名ファイルがある場合は別名を指定する。PCテストは模擬I²C・SPIとメモリ上のFAT16を含む。実機試験ではデモ版、各機種単独、全機種の順に記録して、欠測と書き込み時間を確認する。

ビューアは [Klee One](https://github.com/google/fonts/tree/main/ofl/kleeone) のサブセットを使用。[SIL Open Font License 1.1](viewer/OFL.txt) を同梱する。
