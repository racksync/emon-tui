# Design: sensor registry เพื่อลดจุดที่ต้องแก้เมื่อเพิ่ม sensor

เอกสารนี้เป็นแผน ยังไม่มีโค้ดส่วนใดถูกเขียน. เป้าหมายคือให้การเพิ่ม sensor หนึ่งตัวเหลือการแก้ 1 ถึง 2 บรรทัด จากเดิม 9 จุดในโค้ดกับอีก 2 ไฟล์ (finding M1 ใน [01-findings.md](01-findings.md)).

งานเรียงเป็น 9 หน่วย ชื่อ RF0 ถึง RF8. แต่ละหน่วยเป็น PR เดียวที่ revert ได้โดยลำพัง. รหัส RF ไม่เกี่ยวกับ finding หมวด R ใน 01.

| หน่วย | งานใน [02-roadmap.md](02-roadmap.md) |
|---|---|
| RF0 | P1-1 |
| RF1 | P1-2 |
| RF2 | P1-3 |
| RF3 ถึง RF7 | P1-4 |
| RF8 | ส่วนแรกของ P2-2 |

```
RF0 ── RF1 ── (P0-2 ถึง P0-10) ── RF3 ── RF4 ── RF5 ── RF6 ── RF7 ── RF8
  └─── RF2 ────────────────────────┘
```

RF2 แตกจาก RF0 ได้เลยและต้องเข้าก่อน RF3. หน่วยอื่นเรียงต่อกัน.

## ปัญหา

รายการ sensor ชุดเดียวกันถูกเขียนด้วยมือ 6 ที่ในโค้ด: `Entities`, template เริ่มต้น, `EntityAvailability` (struct กับ impl อีก 2 ตัว), `PowerData`, struct literal ใน `fetch_power_data` และ `configured_entity_ids`. UI เขียนซ้ำอีกชุดหนึ่งเป็น statement 4 ตัวต่อ sensor.

สองจุดนี้คือ root cause:

1. **รายการ sensor ไม่ได้เป็น data.** มันเป็นชื่อ field ที่กระจายอยู่ใน struct หลายตัว โค้ดจึงวนรอบรายการไม่ได้ และต้องเขียนซ้ำทุกที่ที่ต้องใช้ทั้งรายการ.
2. **ค่ากับ availability อยู่คนละ field.** `PowerData.battery_soc` เป็น `f64` ที่มีค่าเสมอ ส่วน `available.battery_soc` เป็น `bool` แยกต่างหาก. โค้ดที่อ่านค่าโดยไม่อ่าน flag ยัง compile ผ่าน. Finding Z1, Z3 และ Z5 เกิดจากจุดนี้ทั้งหมด.

## รูปทรงที่เทียบ

| | A: registry เป็นตาราง และ `Reading` รวมค่ากับสถานะ | B: macro สร้าง struct เดิมให้ | C: หน้าจอกำหนดจาก config ทั้งหมด |
|---|---|---|---|
| จุดแก้เมื่อเพิ่ม sensor | 1 บรรทัดในตาราง และ 1 บรรทัดถ้าจะวางในการ์ด | 1 บรรทัดใน macro และ UI อีก 4 statement | 0 ในโค้ด |
| สถานะที่ผิดยังเขียนได้หรือไม่ | ไม่ได้. ต้อง match `Reading` ก่อนได้ตัวเลข | ได้. ค่ากับ flag ยังแยกกัน | ไม่ได้ |
| รองรับ text, เวลา, สกุลเงิน | ได้ ผ่าน `Kind` | ต้องเขียนกรณีพิเศษเพิ่ม | ได้ |
| ขนาดการเปลี่ยน UI | แก้จุดอ่านค่าทุกจุดหนึ่งรอบ | ไม่แตะ | เขียนใหม่ |
| ภาระของคนอ่านโค้ด | ตารางเดียว อ่านตรง ๆ | ต้องขยาย macro ในหัวเพื่อรู้ว่า field มาจากไหน | ต้องอ่าน config ประกอบโค้ด |
| ความเสี่ยง | กลาง. มี golden frame ยึดไว้ | ต่ำ | สูง. เปลี่ยนรูปแบบ config ของผู้ใช้ |

**เลือก A.** B ลดงานพิมพ์แต่เก็บ root cause ข้อ 2 ไว้ครบ จึงไม่ปิด bug ตระกูล Z. C แก้ปัญหาที่ยังไม่มีใครเจอ และบังคับให้ผู้ใช้เขียน config ใหม่. C ต่อยอดจาก A ได้ภายหลังโดยให้ผู้ใช้เพิ่มแถวเองบน registry ที่มีอยู่.

## รูปทรงเป้าหมาย

### Registry

ไฟล์ใหม่ `src/sensors.rs` เป็นที่เดียวที่ประกาศ sensor.

```rust
pub enum Unit { Watt, WattHour, Volt, Ampere, Hertz, Celsius, Percent, Money, MoneyPerKwh }

pub enum Kind { Number(Unit), Timestamp, Text }

pub enum Need { Required, Optional }

pub enum Group { Core, Battery, Inverter, Grid, DailyEnergy, Lifetime, Peaks, Forecast, Tou, Cost, Strings }

pub struct SensorSpec {
    pub id: SensorId,
    pub key: &'static str,      // key ใน [home_assistant.entities] เหมือนเดิมทุกตัว
    pub label: &'static str,    // ข้อความบนจอ
    pub kind: Kind,             // Number พกหน่วยฐาน ใช้เมื่อ Home Assistant ไม่บอกหน่วย
    pub group: Group,
    pub need: Need,
    pub example: &'static str,  // entity id ตัวอย่างแบบทั่วไป สำหรับ config เริ่มต้น
}

sensors! {
    SolarProduction => ("solar_production", "Solar Production", Number(Watt), Core, Required, "sensor.solar_production"),
    BatterySoc => ("battery_soc", "SOC", Number(Percent), Battery, Optional, "sensor.battery_soc"),
    AllTimeLoadPeak => ("all_time_load_peak", "All-Time Load Peak", Number(Watt), Peaks, Optional, "sensor.all_time_load_peak"),
    InverterStatus => ("inverter_status", "Status", Text, Inverter, Optional, "sensor.inverter_status"),
    // อีก 40 บรรทัด
}
```

`sensors!` เป็น `macro_rules!` ประมาณ 25 บรรทัด. มันสร้าง `enum SensorId`, ค่าคงที่ `SensorId::COUNT` และ `const SENSORS: [SensorSpec; SensorId::COUNT]` จากรายการเดียว.

หน่วยอยู่ใน `Kind::Number` เท่านั้น. Sensor ชนิด text หรือเวลาจึงไม่มีหน่วยให้ใส่ผิด.

### Reading และ Snapshot

```rust
pub enum Reason { Missing, InvalidState, Unparseable, UnitMismatch }

pub enum Reading {
    NotConfigured,
    Unavailable(Reason),
    Number { value: f64, held_for: Option<Duration> },
    Time(String),
    Text(String),
}

pub struct Snapshot {
    readings: [Reading; SensorId::COUNT],
    pub taken: Instant,
    pub wall: SystemTime,
}

impl Snapshot {
    pub fn get(&self, id: SensorId) -> &Reading;
    pub fn number(&self, id: SensorId) -> Option<f64>;
    pub fn unavailable(&self) -> impl Iterator<Item = (SensorId, Reason)> + '_;
}
```

`Reading` แทนทั้ง `PowerData` และ `EntityAvailability`. โค้ดที่ต้องการตัวเลขต้องผ่าน `match` หรือ `number()` ซึ่งคืน `Option`. การเขียน gauge ของ SOC ให้แสดง `0%` เมื่อไม่มีข้อมูลจึงต้องเขียน `unwrap_or(0.0)` เองอย่างจงใจ.

`value` อยู่ในหน่วยฐานของ sensor เสมอ เช่น W หรือ Wh. การแปลงเกิดครั้งเดียวที่ขอบระบบ.

`held_for` บอกว่าค่าของ sensor บังคับถูกถือมานานเท่าไร. UI ใช้แสดงเครื่องหมาย และ `snapshot_from_states` ใช้ตัดค่าที่เก่าเกินเพดาน (finding Z6).

`Reason` ทำให้ overlay รายละเอียด sensor บอกได้ว่าแต่ละตัวใช้ไม่ได้เพราะอะไร (finding R12).

### Config

```rust
pub struct EntityId(String);   // ผ่านการตรวจรูปแบบ domain.object_id แล้ว

pub struct EntityMap([Option<EntityId>; SensorId::COUNT]);

impl EntityMap {
    pub fn parse(raw: &BTreeMap<String, String>) -> Result<Self, ConfigError>;
    pub fn configured(&self) -> impl Iterator<Item = (SensorId, &EntityId)> + '_;
}
```

`[home_assistant.entities]` ถูกอ่านเป็น map ของ string ก่อน แล้ว `EntityMap::parse` ตรวจที่ขอบระบบครั้งเดียว:

- Key ที่ไม่อยู่ใน registry ถูกรายงานพร้อมชื่อ key (finding C1). จะเป็น error หรือคำเตือนดูคำถามข้อ 2 ท้ายเอกสาร.
- Sensor บังคับที่ขาดหรือว่างเป็น error (finding C2).
- Sensor ไม่บังคับที่เป็น `""` ถือว่าไม่ได้ config.

ชื่อ key ทั้ง 44 ตัวไม่เปลี่ยน. Config ของผู้ใช้ปัจจุบันจึงใช้ต่อได้.

### Fetch

```rust
pub struct SnapCtx { pub tz: Tz, pub now: Instant, pub wall: SystemTime, pub max_hold: Duration }

pub fn snapshot_from_states(
    states: &HashMap<String, RawState>,
    entities: &EntityMap,
    prev: Option<&Snapshot>,
    ctx: &SnapCtx,
) -> Snapshot;
```

ฟังก์ชันนี้ pure และวนรอบ `SENSORS`. มันแทน struct literal 51 บรรทัด, `from_states`, `configured_entity_ids` และ `unavailable_entities`. รายการ id ที่ต้องขอและรายการ sensor ที่ใช้ไม่ได้กลายเป็นค่าที่คำนวณจาก `EntityMap` และ `Snapshot` จึงหลุดจากกันไม่ได้อีก (finding M2).

### หน่วยที่ขอบระบบ

`RawState` อ่าน `attributes.unit_of_measurement` เพิ่มหนึ่ง field. ส่วนอื่นของ `attributes` ยังถูกข้ามเหมือนเดิม.

| หน่วยจาก Home Assistant | ผล |
|---|---|
| `W`, `kW`, `MW` | `Unit::Watt` คูณ 1, 1,000, 1,000,000 |
| `Wh`, `kWh`, `MWh` | `Unit::WattHour` คูณ 1, 1,000, 1,000,000 |
| `V`, `A`, `Hz`, `%` | ตรงตัว |
| `°C`, `°F` | `Unit::Celsius` โดยแปลง °F |
| ไม่มีหน่วย | ใช้หน่วยฐานของ sensor ตามพฤติกรรมวันนี้ |
| หน่วยที่ไม่อยู่ในตารางนี้ | ใช้ค่าตามเดิมเหมือนไม่มีหน่วย และแสดงคำเตือนใน overlay |
| หน่วยที่รู้จักแต่คนละมิติกับ sensor | `Reading::Unavailable(Reason::UnitMismatch)` |

แถว "ไม่อยู่ในตาราง" เลือกทางที่ไม่ทำให้ค่าที่เคยแสดงได้หายไปหลังอัปเกรด.

การแสดงผลเลือก prefix เอง: `fmt_power` เลือก W, kW หรือ MW และ `fmt_energy` เลือก Wh, kWh หรือ MWh. จุด format ประมาณ 20 จุดใน `src/ui.rs` ยุบเหลือ 2 ฟังก์ชัน (finding U1, U2, U9).

### UI

```rust
const BATTERY_CARD: &[SensorId] = &[BatterySoc, BatteryVoltage, BatteryCurrent, BatteryTemp];

fn reading_cell(spec: &SensorSpec, reading: &Reading) -> (String, Style);
```

การ์ดที่เป็นตารางธรรมดากลายเป็นรายการ `SensorId`. `reading_cell` เป็นที่เดียวที่ตัดสินเรื่อง `******`, การเลือกหน่วย และสีเตือน. สีเตือนจึงไม่ถูกคำนวณจากค่า 0.0 ของ sensor ที่ใช้ไม่ได้อีก (finding Z5). Widget เฉพาะทาง ได้แก่ gauge, กราฟ, แท่ง daily และข้อความ battery power ยังเขียนมือ และอ่านค่าผ่าน `Snapshot::number`.

`AppState` เก็บ `latest: Option<Snapshot>` กับ `history: VecDeque<HistoryPoint>` โดย `HistoryPoint` มีแค่เวลากับ 3 ค่าที่กราฟใช้ (finding E2).

## หลังทำเสร็จ การเพิ่ม sensor หน้าตาเป็นอย่างไร

เพิ่ม `tou_status`:

```rust
TouStatus => ("tou_status", "TOU Status", Text, Tou, Optional, "sensor.tou_status"),
```

และถ้าจะให้ขึ้นการ์ด:

```rust
const TOU_CARD: &[SensorId] = &[TouStatus, OnPeakRate, OffPeakRate];
```

`config.toml.example` ถูกตรวจด้วย test ที่สร้างข้อความจาก registry แล้วเทียบกับไฟล์. ตัวเลขจำนวน sensor ในเอกสารอ้าง `SensorId::COUNT`.

## สิ่งที่ถูกลบ

| บล็อก | ตำแหน่งวันนี้ | บรรทัด |
|---|---|---|
| `EntityAvailability` และ impl 2 ตัว | `src/state.rs:26-184` | 159 |
| Struct literal ใน `fetch_power_data` | `src/state.rs:493-543` | 51 |
| `configured_entity_ids` | `src/state.rs:689-747` | 59 |
| `Entities` | `src/config.rs:365-431` | 67 |
| Template เริ่มต้น | `src/config.rs:506-584` | 79 |

รวม 415 บรรทัดที่เขียนรายการ sensor ซ้ำ. สิ่งที่มาแทนคือตารางประมาณ 44 บรรทัด, macro ประมาณ 25 บรรทัด และโค้ดของ `Reading`, `Snapshot`, `EntityMap` กับ `snapshot_from_states` ซึ่งยังไม่ได้เขียน. ผลต่างสุทธิจึงยังไม่รู้ และจะรู้เมื่อทำถึง RF6.

## ข้อเท็จจริงเดียวที่ทำให้การ refactor นี้ปลอดภัย

Golden frame ที่สร้างจาก fixture เดียวกันต้องเหมือนเดิมทุก byte ก่อนและหลัง RF3, RF4, RF5 และ RF6. ทั้งสี่หน่วยเปลี่ยนโครงสร้างโดยไม่เปลี่ยนสิ่งที่ผู้ใช้เห็น.

สถานะวันนี้: **ยังไม่พิสูจน์** เพราะ golden frame ยังไม่มี. RF0 คือการสร้างมัน และต้องเสร็จก่อนแตะโครงสร้าง.

## แผนเป็นหน่วยที่ตรวจได้

Probe มาตรฐานสองตัวที่ใช้ในช่อง perf. วัดบน trunk ก่อนเริ่มแต่ละหน่วย แล้วบันทึกค่าไว้ใน PR.

- **probe-idle**: รัน `emon --demo` ที่จอ 120×40 นาน 60 วินาที. อ่าน `ps -o %cpu= -p <pid>` ทุกวินาที แล้วใช้ค่ามัธยฐาน. ไม่ผ่านเมื่อเกิน 1.2 เท่าของ baseline.
- **probe-rss**: รัน `emon --demo` จน history เต็ม แล้วอ่าน `ps -o rss= -p <pid>`. ไม่ผ่านเมื่อเกิน 1.2 เท่าของ baseline.

Probe ทั้งสองต้องใช้ `--demo` จึงเริ่มใช้ได้ตั้งแต่ RF1.

### RF0: pin พฤติกรรมปัจจุบัน

- [ ] ขึ้นกับ: งาน rework ถูก commit แล้ว (P0-1).
- [ ] ไฟล์: `src/state.rs`, `src/ui.rs`, `tests/` ใหม่.
- [ ] สิ่งที่ทำ: แยกครึ่ง pure ของ `fetch_power_data` ออกเป็นฟังก์ชันที่รับ state map. เพิ่ม `render_at(frame, app, now)` ที่รับเวลาจากภายนอก และให้ `render` เรียกมันด้วยนาฬิกาจริง. เพิ่ม test การ map ที่ใช้ fixture 44 entity ซึ่งแต่ละตัวมีค่าไม่ซ้ำกัน. เพิ่ม golden frame ด้วย `ratatui::backend::TestBackend`.
- [ ] ผลที่เห็น: ไม่มีอะไรเปลี่ยนบนจอ.
- [ ] Unit: test การ map ล้มเมื่อสลับ field สองตัวใน literal. Golden frame ครอบ 7 สถานะที่มีอยู่วันนี้ ที่ทุกขนาดจอในชั้น 4 ของ [04-test-and-rollback-plan.md](04-test-and-rollback-plan.md).
- [ ] Live: เจ้าของ repo รันกับ Home Assistant จริง 1 นาทีที่ขนาดจอเดิม. ผ่านเมื่อ layout และชุดแถวเหมือนก่อนแก้. ค่าตัวเลขต่างได้ตามข้อมูลสด.
- [ ] Perf: `render` เพิ่มการส่งต่อ argument หนึ่งตัว. ไม่วัดในหน่วยนี้เพราะ probe ต้องใช้ `--demo` จาก RF1.

Golden frame ของ RF0 จะบันทึก bug ที่มีอยู่ไว้ด้วย เช่น `0%` ของ SOC. ให้ใส่รหัส finding กำกับไว้ที่ test เพื่อให้การแก้ใน P0 แสดงเป็น diff ที่ตั้งใจ.

### RF1: `StateSource` และ `--demo`

- [ ] ขึ้นกับ: RF0.
- [ ] ไฟล์: `src/homeassistant.rs`, `src/state.rs`, `src/main.rs`, `src/demo.rs` ใหม่.
- [ ] สิ่งที่ทำ: ให้ `run_fetch_loop` รับ `S: StateSource` แทน `Arc<HomeAssistant>`. เพิ่ม `DemoSource` ที่สร้าง state สังเคราะห์ และ flag `--demo`.
- [ ] ผลที่เห็น: `emon --demo` แสดงหน้าจอเต็มโดยไม่มี config และไม่มี network.
- [ ] Unit: test ของ fetch loop ด้วย source ปลอมและเวลาที่หยุดไว้ (`tokio::time::pause`): fetch แรกทันที, รอบถัดไปตาม interval, backoff 2 เท่าจนถึง 30 วินาที.
- [ ] Live: รัน `emon --demo` 2 นาที. ผ่านเมื่อสถานะเป็น LIVE และกราฟมี 3 เส้น.
- [ ] Perf: วัด probe-idle และ probe-rss เป็น baseline แรก.

### RF2: ลบของตาย

- [ ] ขึ้นกับ: RF0.
- [ ] ไฟล์: `src/state.rs`, `src/config.rs`, `src/homeassistant.rs`, `src/ui.rs`, `Cargo.toml`, `Cargo.lock`, `CLAUDE.md`, `MISSING_SENSORS.md`.
- [ ] สิ่งที่ทำ: ลบรายการใน finding M3 และ C9. เปลี่ยนชื่อ `render_reserved_space`. แก้ข้อความใน finding M7.
- [ ] ผลที่เห็น: ไม่มีอะไรเปลี่ยนบนจอ.
- [ ] Unit: test เดิมและ golden frame ผ่านโดยไม่แก้.
- [ ] Live: `emon --demo` 1 นาที หน้าจอเหมือนเดิม.
- [ ] Perf: probe-idle ไม่เกิน 1.2 เท่าของ baseline.

### RF3: registry และผู้ใช้รายแรก

- [ ] ขึ้นกับ: RF1, RF2 และ P0-9.
- [ ] ไฟล์: `src/sensors.rs` ใหม่, `src/state.rs`, `src/config.rs`.
- [ ] สิ่งที่ทำ: เพิ่ม `SensorId`, `SensorSpec`, `SENSORS`. ให้ `configured_entity_ids` วนรอบ registry แล้วลบรายการที่เขียนมือ. เพิ่ม test ว่า key ใน registry ตรงกับ key ใน `config.toml.example`.
- [ ] ผลที่เห็น: ไม่มีอะไรเปลี่ยนบนจอ.
- [ ] Unit: key ไม่ซ้ำ, `SENSORS[i].id as usize == i`, จำนวนเท่ากับ 44, golden frame ผ่านโดยไม่แก้.
- [ ] Live: `emon --demo` 1 นาที หน้าจอเหมือนเดิม.
- [ ] Perf: probe-idle ไม่เกิน 1.2 เท่าของ baseline.

### RF4: `EntityMap`

- [ ] ขึ้นกับ: RF3.
- [ ] ไฟล์: `src/config.rs`, `src/state.rs`.
- [ ] สิ่งที่ทำ: แทน struct `Entities` ด้วย `EntityMap` และย้ายผู้ใช้ทุกจุดในรอบเดียว. ยังไม่เพิ่มกฎ validation ใหม่.
- [ ] ผลที่เห็น: ไม่มีอะไรเปลี่ยนบนจอ. Config เดิมอ่านได้เหมือนเดิม.
- [ ] Unit: config ตัวอย่างและ config ขั้นต่ำ 4 key parse ได้ผลเท่าเดิม. Golden frame ผ่านโดยไม่แก้.
- [ ] Live: เจ้าของ repo รันด้วย config จริงของตัวเอง. ผ่านเมื่อ sensor ที่เคยแสดงค่ายังแสดงค่า.
- [ ] Perf: probe-idle ไม่เกิน 1.2 เท่าของ baseline.

กฎใหม่ของ finding C1 และ C2 เข้าเป็น PR แยกหลัง RF4 เพราะเปลี่ยนพฤติกรรม (P1-9).

### RF5: `Reading` และ `Snapshot`

- [ ] ขึ้นกับ: RF4.
- [ ] ไฟล์: `src/state.rs`, `src/ui.rs`, `src/main.rs`.
- [ ] สิ่งที่ทำ: แทน `PowerData` และ `EntityAvailability` ด้วย `Snapshot`. ย้ายจุดอ่านค่าใน `src/ui.rs` ทุกจุดในรอบเดียว และลบ struct เดิมใน PR เดียวกัน. เปลี่ยน history เป็น `HistoryPoint`.
- [ ] ผลที่เห็น: ไม่มีอะไรเปลี่ยนบนจอ.
- [ ] Unit: golden frame ผ่านโดยไม่แก้. Test การ map จาก RF0 ผ่านหลังเปลี่ยน assertion ให้อ่านผ่าน `Snapshot::get`.
- [ ] Live: `emon --demo` 5 นาที รวมการ pause, refresh และย่อขยายจอ.
- [ ] Perf: probe-rss ต้องลดลงจาก baseline. probe-idle ไม่เกิน 1.2 เท่า.

RF5 เป็นหน่วยที่ diff ใหญ่ที่สุด. ไม่มีช่วงที่โครงสร้างเก่ากับใหม่อยู่คู่กัน เพราะชั้น compatibility ชั่วคราวมักอยู่ถาวร.

### RF6: แถวแบบ generic

- [ ] ขึ้นกับ: RF5.
- [ ] ไฟล์: `src/ui.rs`.
- [ ] สิ่งที่ทำ: เพิ่ม `reading_cell`, `fmt_power`, `fmt_energy`. เปลี่ยนการ์ด BATTERY, LOAD, GRID, INVERTER และ SUMMARY เป็นรายการ `SensorId`.
- [ ] ผลที่เห็น: ไม่มีอะไรเปลี่ยนบนจอ ยกเว้นจุดที่จดไว้ล่วงหน้าใน PR.
- [ ] Unit: golden frame ผ่าน. จุดที่ต่างต้องมีรายการอธิบายใน PR ทีละบรรทัด.
- [ ] Live: `emon --demo` 2 นาที ที่จอ 100×30 และ 160×50.
- [ ] Perf: probe-idle ไม่เกิน 1.2 เท่าของ baseline.

### RF7: หน่วยที่ขอบระบบ

- [ ] ขึ้นกับ: RF6.
- [ ] ไฟล์: `src/homeassistant.rs`, `src/sensors.rs`, `src/state.rs`.
- [ ] สิ่งที่ทำ: อ่าน `unit_of_measurement` แล้วแปลงตามตารางด้านบน.
- [ ] ผลที่เห็น: sensor ที่รายงานเป็น kW แสดงค่าถูกต้อง. Sensor ที่หน่วยผิดมิติแสดง `******`.
- [ ] Unit: test ที่เริ่มจากล้ม: `1.5` หน่วย `kW` ต้องแสดง `1.50 kW` ไม่ใช่ `0.00 kW`. กรณี `Wh`, `MWh`, `°F`, ไม่มีหน่วย, หน่วยที่ไม่รู้จัก, หน่วยผิดมิติ และ attribute ที่ไม่ใช่ string.
- [ ] Live: `emon --demo` ที่ตั้งให้ sensor หนึ่งตัวรายงานเป็น kW.
- [ ] Perf: เวลา parse payload สังเคราะห์ 5 MB. ไม่ผ่านเมื่อเกิน 1.2 เท่าของค่าที่วัดบน trunk.

### RF8: sensor ใหม่ชุดแรกเป็นการทดสอบรับงาน

- [ ] ขึ้นกับ: RF7 และ page สำหรับวางแถว (P2-1).
- [ ] ไฟล์: `src/sensors.rs`, `src/ui.rs`, `config.toml.example`.
- [ ] สิ่งที่ทำ: เพิ่ม `tou_status`, `on_peak_rate` และ `grid_daily_cost`.
- [ ] ผลที่เห็น: 3 แถวใหม่บนหน้า Cost.
- [ ] Unit: golden frame ใหม่ของหน้า Cost ทั้งกรณีมีค่าและกรณี unavailable.
- [ ] Live: `emon --demo` แสดง 3 แถว. ตั้งให้หนึ่งตัวหายแล้วต้องเห็น `******` ไม่ใช่ `0.00`.
- [ ] Perf: probe-idle ไม่เกิน 1.2 เท่าของ baseline.

เกณฑ์รับงานของทั้งแผน: diff ของ RF8 ใน `src/sensors.rs` ต้องเป็น 3 บรรทัด.

## คำถามที่ต้องตอบด้วย prototype

คืนนี้ห้าม build จึงยังตอบไม่ได้. ให้ทดลองตอนเริ่ม RF3.

1. **Macro หรือเขียนตรง.** ทางเลือกคือเขียน `enum SensorId` กับตาราง `SENSORS` แยกกัน แล้วใช้ test จับความไม่ตรงกัน. ได้ 2 จุดแก้แทน 1 แต่ไม่มี macro ให้ต้องอ่าน. ตัดสินด้วยขนาด diff ของ RF8 และความอ่านง่ายของ error จาก compiler.
2. **Key ที่ไม่รู้จักเป็น error หรือคำเตือน.** Error ชัดเจนกว่า แต่ config เก่าที่มี key ค้างจะเปิดไม่ได้. ทางกลางคือเตือนหนึ่ง release ก่อนเปลี่ยนเป็น error.
3. **Sensor ที่เป็นชุดซ้ำ.** Inverter string มี 3 inverter คูณ 2 string คูณ 2 ค่า. จะเป็น 12 บรรทัดแบน ๆ หรือเป็นกลุ่มที่มี index. เริ่มจากแบบแบน แล้วเปลี่ยนเมื่อมีชุดซ้ำชุดที่สอง.

## ความเสี่ยง

| ความเสี่ยง | พังอย่างไร | ตรวจด้วย |
|---|---|---|
| Config ของผู้ใช้เปิดไม่ได้หลังอัปเกรด | มี key ที่สะกดผิดค้างอยู่ และกฎใหม่ปฏิเสธ | Test ด้วย config ตัวอย่างทุกฉบับ. ข้อความ error ต้องบอกชื่อ key |
| Fetch ทั้งรอบล้มเพราะ attribute เดียว | `unit_of_measurement` ของ entity บางตัวไม่ใช่ string แล้วการ parse ทั้ง response ล้ม | Deserialize แบบยอมรับค่าผิดชนิดเป็นไม่มีหน่วย. Test ใน RF7 |
| ค่าที่เคยแสดงได้กลายเป็น `******` | Sensor รายงานหน่วยที่ตารางไม่รู้จัก | แถว "ไม่อยู่ในตาราง" ใช้ค่าตามเดิม. Test ใน RF7 |
| ลำดับของ sensor ที่ใช้ไม่ได้เปลี่ยน | วันนี้เรียงตาม entity id. Registry เรียงตามลำดับประกาศ | Golden frame ของ overlay |
| ข้อความบนจอขยับเล็กน้อย | `reading_cell` รวม format ที่เคยต่างกันเล็กน้อยต่อแถว | Golden frame ใน RF6 พร้อมรายการจุดต่าง |
| ค่าที่ถือไว้ของ sensor บังคับเปลี่ยนความหมาย | `held_for` ตัดค่าที่เก่าเกินเพดาน | Test ของ `snapshot_from_states` |
| Macro ทำให้ error ของ compiler อ่านยาก | บรรทัดผิดในตารางให้ error ชี้ไปที่ macro | Prototype ข้อ 1 |
