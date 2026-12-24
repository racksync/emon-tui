# ผลตรวจ: ฟีเจอร์ปัจจุบันและจุดอ่อน

เอกสารนี้เป็น reference. ใช้เปิดหา finding ตามรหัส แล้วไปดูโค้ดตามตำแหน่งที่อ้าง. ลำดับงานอยู่ใน [02-roadmap.md](02-roadmap.md).

## วิธีอ่าน

- ตำแหน่งโค้ดเขียนเป็น `path:line` และอ้าง working tree ที่ยังไม่ commit. ดู SHA-256 ของไฟล์ที่ตรวจใน [README.md](README.md). Branch ที่เก็บรายงานนี้อาจมีไฟล์ source รุ่นเก่ากว่า เลขบรรทัดจึงอาจไม่ตรงบน branch นั้น.
- สถานะมีสองค่า.
  - **ยืนยัน** หมายถึงอ่านโค้ดแล้วเดินตามเส้นทางได้ครบทุกขั้น หรือมีหลักฐานอยู่ใน repo เอง เช่น `emon-tui.png`.
  - **สงสัย** หมายถึงผลขึ้นกับ runtime, library, terminal หรือระบบภายนอก และยังไม่ได้รันพิสูจน์.
- คืนนี้ไม่มีการ build หรือรันอะไรเลย. คำว่า "ยืนยัน" จึงหมายถึงยืนยันด้วยการอ่าน ไม่ใช่ด้วยการรัน.
- ระดับ: สูง, กลาง, ต่ำ. วัดจากผลต่อความถูกต้องของตัวเลขที่ผู้ใช้เห็น และต่อการใช้งาน terminal.
- รหัส finding: U หน่วย, Z ค่า 0 ปลอม, T TOU และ cost, R error และ reconnect, C config, S security, X UX, M maintainability, E performance. รหัส `P0-1` ถึง `P2-9` เป็นรหัสงานใน 02 และรหัส `RF0` ถึง `RF8` เป็นหน่วย refactor ใน 03.

## ฟีเจอร์ปัจจุบัน

| ฟีเจอร์ | ตำแหน่ง |
|---|---|
| ดึง state ทั้งหมดด้วย `GET /api/states` หนึ่ง request ต่อรอบ แล้วกรองเหลือ id ที่ config ไว้ | `src/homeassistant.rs:47-82` |
| UI loop 100 ms ที่ไม่รอ network คู่กับ background fetch task | `src/main.rs:84-86, 95-175`, `src/state.rs:385-433` |
| Backoff `min(interval × 2^failures, 30s)` | `src/state.rs:600-609` |
| Pause/resume, refresh ทันที, help overlay, error popup | `src/main.rs:141-171`, `src/ui.rs:191-233, 1554-1615` |
| Sleep/wake guard: เทียบ wall clock กับ monotonic clock ถ้าต่างกันเกิน 5 วินาทีให้ล้าง history | `src/main.rs:101-109`, `src/state.rs:362-366, 616-627` |
| สถานะ LIVE / SYNC / STALE, PAUSED, จำนวน sensor ที่ใช้ไม่ได้ | `src/ui.rs:252-282, 373-391` |
| Gauge 3 ตัว: solar, load, SOC | `src/ui.rs:432-507` |
| การ์ด 4 กลุ่ม: daily energy, realtime power, system status (2x2), summary & statistics | `src/ui.rs:696-1399` |
| กราฟ power history 3 เส้น พร้อม decimation | `src/ui.rs:509-669` |
| Sensor ที่ใช้ไม่ได้แสดง `******`. Sensor บังคับ 4 ตัวถือค่าล่าสุดไว้ | `src/state.rs:470-479, 555-595`, `src/ui.rs:69-79` |
| ตรวจ config ก่อนแตะ terminal. สร้าง config เริ่มต้นแบบ atomic ด้วยสิทธิ์ 0600 ใน directory 0700 | `src/main.rs:49-52`, `src/config.rs:61-191, 433-618` |
| HTTP: Bearer token, timeout 5 วินาที, ไม่ตาม redirect, `Debug` ที่ปิดบัง token | `src/homeassistant.rs:19-37` |
| CLI: `-c/--config`, `-h`, `-v` | `src/main.rs:23-43` |

Sensor มี 44 key (บังคับ 4, ไม่บังคับ 40) ที่ `src/config.rs:365-431`. UI แสดง 41 ตัว. อีก 3 ตัวถูกดึงทุกรอบแต่ไม่ถูกแสดง ได้แก่ `grid_ct_power`, `remaining_solar`, `essential_power` (`src/state.rs:46-48, 58-60, 63-65`).

Unit test มี 42 ตัว: `src/state.rs` 22 ตัว, `src/config.rs` 20 ตัว. `src/ui.rs`, `src/main.rs`, `src/homeassistant.rs` ไม่มี test.

## 1. หน่วย W, kW, Wh, kWh

**U1. ยืนยัน, สูง. แถว peak 3 แถวแสดงค่าดิบแล้วต่อท้ายว่า kW.**
`src/ui.rs:1283, 1286, 1292` ใน `render_reserved_space` พิมพ์ `{:.2} kW` โดยไม่หาร 1000. ค่า power จุดอื่นทุกจุดหาร 1000 ก่อน (`src/ui.rs:461-462, 520, 746-749, 836, 1448-1450`). หลักฐานอยู่ใน `emon-tui.png`: หน้าจอเดียวกันแสดง load `1.1 kW` แต่แสดง peak เป็น `17800.00 kW`, `13051.00 kW`, `11820.00 kW`. ค่าจริงคือ 17.80, 13.05, 11.82 kW.

**U2. ยืนยัน, สูง. ไม่มี unit model. นี่คือ root cause ของ U1.**
`EntityState` เก็บแค่ `entity_id` กับ `state` (`src/homeassistant.rs:6-10`) และทิ้ง `unit_of_measurement` ที่ Home Assistant ส่งมา. โค้ดจึงสมมติว่า power เป็น W และ energy เป็น kWh แล้วกระจายสมมติฐานนี้ไว้ตามจุด format ประมาณ 20 จุดใน `src/ui.rs`. Sensor ที่รายงานเป็น kW หรือ Wh จะแสดงผิด 1000 เท่าโดยไม่มีอะไรเตือน. `README.md:171` บอกสมมติฐานเฉพาะ W.

**U3. ยืนยัน, กลาง. ค่า scale เดียวใช้กับทุกอย่าง.**
`max_solar_watts()` กำหนดทั้ง gauge ของ solar, gauge ของ load, `load_ratio` และค่าสูงสุดแกน Y ของกราฟ (`src/ui.rs:453-458, 554-557`, `src/state.rs:486-491`). Load หรือ battery power ที่เกินกำลัง PV ถูก clamp ที่ gauge และหลุดขอบบนของกราฟ. "Load Ratio" คือ load หารด้วยกำลัง PV สูงสุด ชื่อจึงไม่ตรงกับความหมาย.

**U4. ยืนยัน, กลาง. Trend ผิดเมื่อค่าเป็นลบหรือเป็นศูนย์.**
`get_power_trend` (`src/ui.rs:1426-1444`) เทียบสองตัวอย่างล่าสุดด้วย `× 1.05` และ `× 0.95`. ค่าคงที่ −2 W ให้ผล "Rising" เพราะ `-2 > -2.1`. ค่าที่ขยับจาก 0 เป็น 1 W ก็เป็น "Rising". Trend ของ battery เขียนตายเป็น `→` (`src/ui.rs:762`).

**U5. ยืนยัน, กลาง. ชื่อ key ใน config ไม่บอกหน่วยสม่ำเสมอ.**
`max_solar_power` เป็น W, `max_daily_energy` เป็น kWh, `battery_capacity_kwh` เป็น kWh (`src/config.rs:200-208`). มี key เดียวที่มีหน่วยอยู่ในชื่อ.

**U6. ยืนยันจากโค้ด, ผลที่ตาเห็นสงสัย, ต่ำ. แกน Y ใช้ step 2 kW ตายตัว.**
`src/ui.rs:556-574`. ระบบเล็กกว่า 2 kW ใช้แกน 0 ถึง 2. ระบบ 100 kW ได้ label 51 ตัว. `emon-tui.png` ของรุ่นเก่าแสดง label เบียดกันไม่สม่ำเสมอแม้บนจอใหญ่ และโค้ดปัจจุบันยังใช้ loop แบบเดียวกัน.

**U7. ยืนยัน, ต่ำ. Label แกน X ปัดผิด.**
`src/ui.rs:635-641` ใช้ `{:.1}` กับ 25% และ 75% ของช่วงเวลา. ช่วง 1 นาทีจึงได้ `0.2`, `0.5`, `0.8` ตามที่เห็นใน `emon-tui.png`.

**U8. สงสัย, กลาง. เครื่องหมายของ battery power ตายตัว.**
`format_battery_power` (`src/ui.rs:1446-1456`) ถือว่าค่าบวกคือ charging. Integration ที่ใช้เครื่องหมายตรงข้ามจะได้ข้อความสลับกัน. ตั้งค่าไม่ได้.

**U9. ยืนยัน, ต่ำ. kWh คงเหลือเป็นค่าประมาณเชิงเส้น.**
`src/ui.rs:465-467, 810-812` คูณ SOC กับ `battery_capacity_kwh` ตรง ๆ. หน้าจอไม่ได้บอกว่าเป็นค่าประมาณ. Energy สะสมตลอดอายุแสดงเป็น kWh เสมอ ไม่ขยับเป็น MWh (`src/ui.rs:1277, 1326`).

## 2. ค่า 0 ปลอม และความซื่อสัตย์ของข้อมูล

หลักการออกแบบใน `CLAUDE.md` คือ sensor ที่ใช้ไม่ได้ต้องไม่แสดงเป็น `0.0` สด. จุดต่อไปนี้ยังฝ่าฝืนหลักการนั้น.

**Z1. ยืนยัน, สูง. Gauge ของ SOC ไม่เช็ค availability.**
`src/ui.rs:447, 465-470` อ่าน `battery_soc` ตรง ๆ. เมื่อไม่ได้ config หรือ sensor ใช้ไม่ได้ gauge แสดง `0% (0.00 kWh)`. การ์ด BATTERY ด้านล่างแสดง `******` ถูกต้อง (`src/ui.rs:806-816`). หน้าจอเดียวกันจึงขัดกันเอง.

**Z2. ยืนยัน, กลาง. ยังไม่มีข้อมูลแต่แสดงเป็น 0.**
ก่อน fetch แรกสำเร็จ และหลัง clock jump ที่ล้าง history (`src/state.rs:362-366`) gauge กับแถว realtime แสดง `0.0 kW` ใต้สถานะ "connecting..." (`src/ui.rs:445-448, 733-736, 746-749, 836, 1295, 1401-1407`).

**Z3. ยืนยัน, กลาง. เส้น battery ในกราฟลากที่ 0 เมื่อ sensor ใช้ไม่ได้.**
`src/ui.rs:543` ไม่ดู `available.battery_power`.

**Z4. ยืนยัน, กลาง. Day/Night แสดงเมื่อมีแค่ตัวเดียว.**
`src/ui.rs:1297-1314` ใช้เงื่อนไข `day_consume_available || night_consume_available`. ตัวที่ขาดถูกพิมพ์เป็น `0.00` และสัดส่วนกลายเป็น 100/0.

**Z5. ยืนยัน, กลาง. สีเตือนคำนวณจากค่า 0.0 ของ sensor ที่ใช้ไม่ได้.**
`get_voltage_color(0.0)` ให้สีแดง (`src/ui.rs:892-900`) แล้วถูกใช้กับข้อความ `******` (`src/ui.rs:953, 973`). ผู้ใช้เห็นดอกจันสีแดงซึ่งอ่านได้ว่าแรงดันต่ำวิกฤต.

**Z6. ยืนยัน, สูง. Sensor บังคับถือค่าเก่าได้ไม่จำกัดเวลา.**
`last_good` ใน fetch task ไม่มีอายุ (`src/state.rs:394-396, 417-422, 470-479`). Sensor บังคับที่ตายไปหลายชั่วโมงยังแสดงค่าสุดท้ายเหมือนค่าสด. สิ่งเดียวที่บอกใบ้คือจำนวนรวมใน header. ตัวเลขเองไม่มีเครื่องหมายว่าเป็นค่าที่ถือไว้.

**Z7. ยืนยัน, กลาง. State ที่ parse เป็นตัวเลขไม่ได้กลายเป็น 0.0 ที่ถือว่าใช้ได้.**
`is_invalid_state` รู้จัก 5 marker (`src/state.rs:577-582`). ข้อความอื่น เช่น `NaN`, `inf`, `N/A` ผ่าน `live_state` (`src/state.rs:587-595`) แล้ว `parse_entity_value` คืน `0.0` (`src/state.rs:633-639`). `CLAUDE.md:43` บันทึกพฤติกรรมนี้ไว้ว่าตั้งใจ แต่ผลลัพธ์ขัดกับหลักการเรื่อง 0 ปลอม.

**Z8. ยืนยัน, ต่ำ. รายการ marker มี 3 ชุดที่ไม่เท่ากัน.**
`is_invalid_state` มี 5 ค่า (`src/state.rs:577-582`). `parse_entity_date` มี 7 ค่า (`src/state.rs:651-656`). `filter_status` มี 5 ค่า (`src/ui.rs:84-90`). ผลคือ sensor วันที่ที่รายงาน `Invalid Date` ถูกนับว่าใช้ได้ แล้วแสดงเป็นช่องว่างแทน `******` (`src/ui.rs:1330-1349`).

**Z9. ยืนยัน, ต่ำ. ใช้ string "Unknown" เป็น sentinel ข้าม module.**
`src/state.rs:508-510` ใส่ `"Unknown"` แล้ว `src/ui.rs:795-799` กรองกลับเป็น `******`.

## 3. TOU และ cost

**T1. ยืนยัน. ยังไม่มีในโค้ด.**
`Entities` ไม่มี key ของ TOU หรือ cost (`src/config.rs:365-431`). `MISSING_SENSORS.md:7-18, 54-66` ระบุ TOU 8 ตัวและ cost 9 ตัวว่ารอทำ.

**T2. ยืนยัน. แหล่งข้อมูลยังไม่ต่อถึงกัน.**
`MISSING_SENSORS.md:3` บอกว่า sensor กลุ่มนี้ถูก publish ทาง MQTT. emon อ่านเฉพาะ state จาก REST API ของ Home Assistant. แต่ละตัวจึงต้องมีอยู่เป็น entity ใน Home Assistant ก่อน.

**T3. ยืนยัน. โครงสร้างปัจจุบันรับชนิดข้อมูลของกลุ่มนี้ไม่ได้.**
`tou_status` เป็นข้อความ ("On Peak", "Off Peak"). อัตราค่าไฟเป็นสกุลเงินต่อ kWh. Cost เป็นสกุลเงิน. โมเดลวันนี้มีแค่ `f64` ที่ตีความเป็น W หรือ kWh, string วันที่ และ string สถานะ inverter ที่เขียนเป็นกรณีพิเศษ. Format `{:.2}` ตัดทศนิยมของอัตราค่าไฟที่มักมี 4 ตำแหน่ง.

**T4. ยืนยัน. ค่า 0 ปลอมร้ายแรงกว่าเมื่อเป็นตัวเงิน.**
Bug ตระกูล Z ทุกตัวจะแสดงค่าไฟเป็น `0.00`. ต้องปิดตระกูล Z ก่อนเพิ่ม sensor กลุ่มนี้.

**T5. ยืนยัน. ไม่มีที่บนจอ.**
การ์ดสถิติซ่อนแถวอยู่แล้ว (X3). เพิ่มอีก 17 แถวไม่ได้จนกว่าจะมี page หรือ scroll.

**T6. ข้อเสนอเชิงออกแบบ. ให้ emon แสดงผลอย่างเดียว.**
Home Assistant ควรเป็นเจ้าของช่วงเวลา peak, วันหยุด, ค่า Ft และภาษี. ถ้า emon คำนวณค่าไฟเองจะต้องมี decimal แบบ fixed-point, ปฏิทิน tariff และการจัดการ timezone ซึ่งเกินขอบเขตของ TUI ตัวนี้.

**T7. สงสัย. รายการใน `MISSING_SENSORS.md` อาจซ้ำ.**
รายการ daily battery discharge energy ในหมวด additional (`MISSING_SENSORS.md:85`) ดูซ้ำกับ key `day_battery_discharge` ที่มีอยู่แล้ว (`src/config.rs:398`).

**T8. ยืนยันด้วยการนับ. ต้นทุนของการเพิ่มด้วยโครงสร้างเดิม.**
Sensor ที่รอทำมี 34 ตัว. แต่ละตัวแตะโค้ด 9 จุด (M1). รวมประมาณ 300 จุดแก้ด้วยมือ.

## 4. Error, reconnect, sleep และ wake

**R1. ยืนยัน, สูง. Terminal ไม่ถูกคืนสภาพเมื่อออกด้วย error.**
`?` ที่ `src/main.rs:117, 121, 122` (draw, poll, read) และที่ `src/main.rs:66, 68` (หลังเปิด raw mode แล้ว) return ก่อนถึงโค้ด cleanup ที่ `src/main.rs:181-183`. Panic hook (`src/main.rs:57-62`) ครอบคลุมเฉพาะ panic.

**R2. ยืนยัน, กลาง. ไม่มีการจัดการ signal.**
ค้นคำว่า `signal`, `SIGTERM`, `SIGHUP`, `ctrl_c` ใน `src/` ไม่พบ. `kill` จากอีก shell ทิ้ง terminal ไว้ใน raw mode และ alternate screen.

**R3. ยืนยัน, กลาง. Fetch task ตายแล้วไม่มีใครรู้.**
`JoinHandle` ถูกทิ้ง (`src/main.rs:86`). `try_recv` ถือว่า channel ปิดเหมือน channel ว่าง (`src/main.rs:111-115`). UI จะค้างที่ STALE โดยไม่มี error.

**R4. สงสัย, กลาง. Panic ใน fetch task ทำให้จอพัง.**
Panic hook เป็น global. มันจะออกจาก raw mode และ alternate screen ขณะที่ UI loop ยังวาดต่อ.

**R5. ยืนยัน, สูง. Error ทุกชนิดถูก retry แบบเดียวกันตลอดไป.**
Error เป็น `String` (`src/state.rs:389, 448-455`) จึงแยกชนิดไม่ได้ (`src/state.rs:417-431`). HTTP 401 ถูกยิงซ้ำทุก 30 วินาทีไม่มีวันหยุด. Popup เขียนว่า "CONNECTION ERROR" และ "Auto-reconnecting..." เสมอ (`src/ui.rs:1575-1588`) รวมถึงตอน pause ซึ่งไม่มี retry เกิดขึ้น (`src/state.rs:411`). ผลฝั่ง Home Assistant เช่น log เตือน login ล้มเหลวซ้ำ ๆ ยังเป็นระดับสงสัย.

**R6. ยืนยัน, กลาง. Refresh ไม่ถูกรวม.**
ทุกครั้งที่กด `r` จะส่ง command หนึ่งตัว (`src/main.rs:166-168`). แต่ละตัวทำ fetch เต็มหนึ่งรอบ (`src/state.rs:405`). การกดค้างจึงกลายเป็นการดาวน์โหลด `/api/states` ต่อกันหลายสิบรอบ.

**R7. ยืนยัน, ต่ำ. Command ทำให้ timer เริ่มนับใหม่.**
หลัง `SetPaused` loop สร้าง `sleep(next_delay)` ใหม่ (`src/state.rs:401-415`). การ resume จึงรอเต็ม interval หรือเต็ม backoff ก่อน fetch ครั้งแรก.

**R8. ยืนยัน, กลาง. Clock jump ไม่สั่ง fetch และไม่ล้างค่าที่ถือไว้.**
`handle_clock_jump` ล้างเฉพาะ state ฝั่ง UI (`src/state.rs:362-366`). Fetch task ไม่รู้เรื่อง. ถ้า interval ยาว หน้าจอจะว่างได้นานถึงหนึ่ง interval หลังเครื่องตื่น. `last_good` จากก่อนหลับยังป้อนค่าให้ sensor บังคับได้ (Z6).

**R9. สงสัย, ต่ำ. Popup error แวบขึ้นหลังเครื่องตื่น.**
Request ที่ค้างอยู่ตอนหลับน่าจะล้มเหลว. Popup ที่ขึ้นจะกลืนปุ่มถัดไปหนึ่งครั้ง (`src/main.rs:152-155`).

**R10. ยืนยัน, ต่ำ. Backoff สั้นกว่า interval เมื่อ interval เกิน 30 วินาที.**
`src/state.rs:600-609`. Interval 60 วินาทีจะ retry ที่ 30 วินาที.

**R11. สงสัย, กลาง. Timeout 5 วินาทีครอบการดาวน์โหลด body ทั้งก้อน.**
`src/homeassistant.rs:34` ตั้ง timeout รวม. Instance ใหญ่บน Wi-Fi อาจ timeout เป็นครั้งคราว. ไม่มี connect timeout แยก.

**R12. ยืนยัน, กลาง. ดู error ซ้ำไม่ได้ และไม่รู้ว่า sensor ตัวไหนใช้ไม่ได้.**
Header แสดงแค่จำนวน (`src/ui.rs:384-391`). `consecutive_failures` ถูกนับไว้แต่ไม่มีโค้ดอ่าน (`src/state.rs:289-292, 345, 352`).

**R13. ยืนยัน, กลาง. แกน X ของกราฟใช้ลำดับตัวอย่าง ไม่ใช่เวลา.**
`src/ui.rs:516-521, 576-580`. ช่วง pause, backoff และ outage ถูกบีบหายไป. Label คำนวณจาก timestamp (`src/ui.rs:587-605`) ตำแหน่งกับ label จึงไม่ตรงกันหลังมีช่องว่าง.

**R14. ยืนยัน, ต่ำ. ตัวอย่างเก็บแค่ `Instant`.**
`src/state.rs:258`. ไม่มีเวลานาฬิกาต่อตัวอย่าง จึงทำแกนเวลาจริงไม่ได้ และทำเครื่องหมายช่องว่างข้ามการ sleep ไม่ได้.

**R15. ยืนยัน, ต่ำ. ข้อความ error ซ้อน context สองชั้น.**
`src/state.rs:454` กับ `src/homeassistant.rs:61` ให้ข้อความ "Failed to fetch Home Assistant states: Failed to fetch entity states: ...".

## 5. Config

**C1. ยืนยัน, กลาง. Key ที่สะกดผิดถูกเมินเงียบ ๆ.**
`HomeAssistantConfig` และ `Entities` ไม่มี `deny_unknown_fields` (`src/config.rs:194-210, 365-431`). Key ผิดของ sensor ให้ผล `******` ตลอดไป. Key ผิดของ `fetch_interval_seconds` ให้ค่า default 5 วินาที.

**C2. ยืนยัน, กลาง. ไม่ตรวจ entity id.**
`validate` (`src/config.rs:61-191`) ไม่เช็คว่า id ของ sensor บังคับไม่ว่าง. Sensor ไม่บังคับที่ตั้งเป็น `""` ถูกนับว่า config แล้ว จึงขึ้นเตือน "1 sensor(s) unavailable" ถาวร.

**C3. ยืนยัน, ต่ำ. URL ถูกตรวจแค่ prefix.**
`src/config.rs:70-75`. ค่า `http://` เปล่า ๆ ผ่าน. Path, query และ userinfo ผ่าน แล้วถูกแสดงใน header.

**C4. ยืนยัน, กลาง. `-c` ที่ชี้ไฟล์ที่ไม่มีจะสร้างไฟล์ใหม่ตรงนั้น.**
`src/config.rs:474-480`. พิมพ์ path ผิดจึงได้ไฟล์ขยะ. การรันครั้งแรกจบด้วยข้อความขึ้นต้นว่า "Error:" ทั้งที่ทำงานสำเร็จ.

**C5. ยืนยัน, ต่ำ. ข้อความ error เขียน path ตายตัว.**
ข้อความใน `validate` ระบุ `~/.emon/config.toml` เสมอ แม้ใช้ `-c` (`src/config.rs:67-184`).

**C6. ยืนยัน, กลาง. Config เริ่มต้นมีสองฉบับที่ดูแลด้วยมือ.**
Template ในโค้ด (`src/config.rs:506-584`) กับ `config.toml.example`. แต่ละฉบับมี 44 บรรทัดของ entity. `PLACEHOLDER_TOKEN` (`src/config.rs:8`) ต้องตรงกับบรรทัด token ใน template (`src/config.rs:509`) ด้วยมือเช่นกัน.

**C7. ยืนยัน, ต่ำ. Logic แยกตัวเลขกับหน่วยของ duration ถูกเขียน 3 รอบ.**
`src/config.rs:290-317, 320-343, 347-363`. กรณี `history_duration = ""` พร้อม `history_seconds` ที่ตั้งไว้ จะแสดง "120s" แต่ใช้ค่าอีกตัวจริง (`src/config.rs:253-257, 293-295`).

**C8. ยืนยัน, ต่ำ. ค่า default ผูกกับไซต์เดียว.**
Timezone ตกไปที่ `Asia/Bangkok` (`src/config.rs:225-230`). กำลัง PV 18 kW (`src/config.rs:233-235`). Float voltage 54 V (`src/ui.rs:1414-1418`). Threshold 210/220 V, 35 °C, 80/100 A (`src/ui.rs:883-911`).

**C9. ยืนยัน, ต่ำ. `#[allow(dead_code)]` ที่ไม่จำเป็นแล้ว.**
`src/config.rs:199, 384` ติดอยู่บน field ที่ถูกใช้งานจริง.

## 6. Security และ privacy

**S1. ยืนยัน, กลาง. Struct ที่ถือ token derive `Debug`.**
`Config` และ `HomeAssistantConfig` (`src/config.rs:23, 194-197`) กับ `AppState` (`src/state.rs:278-280`). ค้นแล้วไม่พบการพิมพ์ struct เหล่านี้ด้วย `{:?}` ในวันนี้ ความเสี่ยงจึงแฝงอยู่. `HomeAssistant` มี `Debug` ที่ปิดบัง token แล้ว (`src/homeassistant.rs:19-26`) แนวทางในโค้ดจึงไม่สม่ำเสมอ.

**S2. สงสัย, กลาง. Error จากการ parse TOML อาจพิมพ์บรรทัด token.**
`src/config.rs:498-499` ส่ง error ของ `toml` ออกไปตรง ๆ. Error ของ crate นี้แสดงบรรทัดต้นทางที่ผิด. ถ้า syntax ผิดบนบรรทัด `token` ค่า token จะออกจอและค้างใน scrollback.

**S3. ยืนยัน, ต่ำ. Token เป็น plaintext และยอมรับ `http://`.**
`src/config.rs:70`. Token วิ่งบน LAN แบบไม่เข้ารหัสเมื่อใช้ `http://`. การปิด redirect ช่วยกันกรณี downgrade. ไม่มีตัวเลือกเก็บใน keychain.

**S4. ยืนยัน, ต่ำ. Directory ที่มีอยู่แล้วไม่ถูกปรับสิทธิ์.**
`src/config.rs:440-457` ตั้ง 0700 เฉพาะตอนสร้าง. ไฟล์ถูกปรับเป็น 0600 เสมอ (`src/config.rs:485-493`) รวมถึงไฟล์ที่ระบุด้วย `-c` และถ้าปรับไม่สำเร็จก็ไม่มีคำเตือน.

**S5. ยืนยัน, กลาง. Template เริ่มต้นใช้ entity id เฉพาะไซต์.**
`src/config.rs:520-583` ต่างจาก `config.toml.example` ที่ใช้ id แบบทั่วไปทั้งหมด. สองฉบับตรงกันเพียง 8 จาก 44 id. ผู้ใช้ใหม่ทุกคนจึงได้ config ที่ชี้ไปยัง id ซึ่งไม่มีใน Home Assistant ของตัวเอง.

**S6. ยืนยัน, ต่ำ. URL ของ Home Assistant แสดงตลอด.**
`src/ui.rs:340-345` แสดง "Connected to:" แม้ยังต่อไม่ได้. Path ของ config ที่กำหนดเองก็แสดง (`src/ui.rs:332-338`). `emon-tui.png` ต้องถูกปิดบัง URL ด้วยมือ. ไม่มีโหมดสำหรับถ่าย screenshot.

**S7. ยืนยัน. Workflow ใน working tree เข้มขึ้นแต่ยังไม่เคยถูกรัน.**
Action ถูก pin ด้วย SHA, cargo ใช้ `--locked`, permission ระดับบนเป็น `contents: read`, มี audit job และมี job ตรวจ version ก่อน release. รุ่นนี้ยังไม่เคยขึ้น remote จึงยังไม่เคยรัน. `cargo audit` ยังไม่เคยรันบนเครื่องพัฒนา. ส่วน workflow รุ่นบน `main` เคยรันอย่างน้อยหนึ่งครั้ง: release `v0.1.0` ถูกสร้างโดย `github-actions[bot]` เมื่อ 2026-01-28. รายการ workflow run ที่ API ของ remote แสดงในวันที่ 2026-12-25 มี 0 รายการ จึงไม่มีบันทึกให้ดูว่า `rust.yml` เคยผ่านหรือไม่.

**S8. ยืนยัน, ต่ำ. กฎ prerelease ของ workflow รุ่นที่ commit แล้วกว้างเกินไป.**
`release.yml` บน `main` ใช้ `contains(github.ref_name, 'b')`. Tag ใดที่มีตัว b จะถูกนับเป็น prerelease. รุ่นใน working tree แก้เป็น regex แล้ว.

## 7. Terminal และ TUI UX

**X1. ยืนยัน, สูง. Terminal 80×24 ถูกปฏิเสธ.**
`MIN_HEIGHT` เป็น 25 (`src/ui.rs:137-143`). ขนาดเริ่มต้นของ terminal ส่วนใหญ่คือ 24 แถว. `README.md` ไม่ระบุขนาดขั้นต่ำ.

**X2. สงสัย, สูง. ขนาดขั้นต่ำ 60×25 ใช้งานจริงไม่ได้.**
คำนวณจาก constraint: gauge ได้ประมาณ 2 แถวจากที่ต้องใช้ 3. การ์ดย่อยใน SYSTEM STATUS แบบ 2x2 กว้างประมาณ 14 คอลัมน์ที่จอ 60 และประมาณ 19 ที่จอ 80 (`src/ui.rs:913-927`). คอลัมน์ label กว้างตายตัว 14 ถึง 15 บวกช่องไฟ 3 (`src/ui.rs:941, 962, 978, 1007`). คอลัมน์ค่าจึงเหลือ 0 ถึง 1 ช่อง. ค่าสั้นอย่าง `53.1 V` ต้องใช้จอประมาณ 100 คอลัมน์. SOC พร้อม kWh ต้องใช้ประมาณ 150.

**X3. ยืนยันจากการนับแถว, จำนวนแถวที่เห็นต่อขนาดจอเป็นค่าคำนวณ, สูง. การ์ดสถิติซ่อนแถวเกือบครึ่ง.**
ตารางมี 21 แถว คือข้อมูล 16 แถวกับเส้นคั่น 5 เส้น (`src/ui.rs:1353-1385`). การ์ดต้องสูง 23 บรรทัดรวมขอบ. การ์ดได้ความสูงเท่ากับพื้นที่ตารางลบ 8 (`src/ui.rs:710-714`) และพื้นที่ตารางคือ 44% ของความสูงจอลบ 2 (`src/ui.rs:145-155`). จอจึงต้องสูงประมาณ 73 แถวจึงจะเห็นครบ. ที่จอสูง 55 แถวคำนวณได้ 12 ถึง 13 แถว. `emon-tui.png` ซึ่งเป็น UI รุ่น v0.1.0 บนจอสูงประมาณ 55 แถวแสดง 12 แถว ตัดหลัง "Yesterday Load". แถวข้อมูลที่หายคือ Total Load Consumed, All-Time Energy Peak, Energy Peak Date, Day/Night Consumption และ PV Forecast ทั้งสองแถว. ที่จอเตี้ยกว่าประมาณ 50 แถว `Length(8)` ของการ์ดแถวบนกับ `Min(13)` ของการ์ดแถวล่างรวมกันเกินพื้นที่ ผลจึงขึ้นกับ solver ของ ratatui และยังไม่ได้พิสูจน์.

**X4. สงสัย, กลาง. การ์ดอื่นตัดข้อความบนจอกว้างปกติ.**
REALTIME แบ่งคอลัมน์ 40/35/25% (`src/ui.rs:764-768`). Label และคำว่า "(Charging)" ถูกตัดเมื่อจอแคบกว่าประมาณ 130 คอลัมน์. แท่ง DAILY หายเมื่อจอแคบกว่าประมาณ 96 คอลัมน์ (`src/ui.rs:1059-1064`).

**X5. ยืนยัน, กลาง. Header เป็นบรรทัดเดียวยาวเกิน 100 คอลัมน์.**
`src/ui.rs:358-397` ไม่มี wrap. บนจอแคบ คำเตือน sensor และเวลาจะตกขอบ.

**X6. ยืนยัน, ต่ำ. Header แสดงอายุเดียวกันสองครั้ง.**
`last_fetch` กับ `last_update` ถูกตั้งค่าพร้อมกันเสมอ (`src/state.rs:341-342, 364-365`). Comment ที่ `src/ui.rs:238` บอกว่าเป็นอายุของ fetch attempt ซึ่งไม่จริง.

**X7. สงสัย, กลาง. สีและ glyph ผูกกับ terminal รุ่นใหม่.**
Palette ใช้ `Color::Rgb` ทั้งหมด (`src/ui.rs:18-39`) และสมมติพื้นหลังมืด. Label มี emoji ที่ความกว้างขึ้นกับ terminal (`src/ui.rs:461-469, 824, 1448-1450`). ไม่มี fallback 256 สี และไม่รองรับ `NO_COLOR`.

**X8. ยืนยัน, ต่ำ. คำเตือนใช้สีอย่างเดียว และ threshold ตายตัว.**
`src/ui.rs:883-911`. ไม่มีสัญลักษณ์ประกอบ. ตารางใน `README.md:159-163` ใช้หัวคอลัมน์ Green/Yellow/Red แต่โค้ดใช้ขาว/ส้ม/แดง.

**X9. ยืนยัน, ต่ำ. Label ไม่ตรงกับแหล่งข้อมูล.**
แถว "Frequency" ในการ์ด GRID แสดง `inverter_frequency` (`src/ui.rs:975`). แถว "Voltage" ในการ์ด LOAD แสดง `inverter_voltage` (`src/ui.rs:952`).

**X10. ยืนยัน, ต่ำ. Popup error ตัดคำด้วยจำนวน byte.**
`wrap_text` (`src/ui.rs:1617-1638`) ไม่ตัดคำยาว. URL ในข้อความ error จึงถูกตัดขอบ.

**X11. ยืนยัน, ต่ำ. Decimation หยิบทุกตัวที่ n.**
`src/ui.rs:512-522, 537-539`. Peak ระหว่างตัวอย่างหายไป. ตัวอย่างล่าสุดถูกข้ามเมื่อ `(n − 1) mod step ≠ 0`.

**X12. ยืนยัน, ต่ำ. Gradient เดียวกันมีความหมายต่างกัน.**
Solar, load และ SOC ใช้แดงไปน้ำเงินเหมือนกัน (`src/ui.rs:472-490, 1458-1536`). Load ต่ำจึงเป็นสีแดง.

**X13. ยืนยัน, ต่ำ. Sensor 3 ตัวถูกดึงแต่ไม่แสดง.**
`grid_ct_power`, `remaining_solar`, `essential_power` ถูกนับรวมในคำเตือน unavailable ด้วย.

## 8. Maintainability

**M1. ยืนยัน, สูง. เพิ่ม sensor หนึ่งตัวต้องแก้ 9 จุดในโค้ด และอีก 2 ไฟล์.**

| # | จุด | ตำแหน่ง | Compiler บังคับหรือไม่ |
|---|---|---|---|
| 1 | field ใน `Entities` | `src/config.rs:365-431` | เป็นจุดเริ่ม |
| 2 | template เริ่มต้น | `src/config.rs:506-584` | ไม่ |
| 3 | field ใน `EntityAvailability` | `src/state.rs:32-81` | เป็นจุดเริ่ม |
| 4 | `impl From<&Entities>` | `src/state.rs:83-131` | บังคับ ทั้งที่ไม่มีใครเรียก |
| 5 | `from_states` | `src/state.rs:139-183` | บังคับ |
| 6 | field ใน `PowerData` | `src/state.rs:187-259` | เป็นจุดเริ่ม |
| 7 | struct literal ใน `fetch_power_data` | `src/state.rs:493-543` | บังคับ |
| 8 | รายการใน `configured_entity_ids` | `src/state.rs:692-747` | ไม่ |
| 9 | UI: อ่านค่า, อ่าน flag, format, ใส่แถว | `src/ui.rs` | ไม่ |
| 10 | `config.toml.example` | ไฟล์ | ไม่ |
| 11 | ตัวเลขใน `README.md` และ `MISSING_SENSORS.md` | ไฟล์ | ไม่ |

**M2. ยืนยัน, สูง. จุดที่ 8 พลาดแล้วเงียบ.**
ถ้าลืมเพิ่มใน `configured_entity_ids` โค้ดยัง compile ผ่าน. Sensor ถูกกรองทิ้งจาก response (`src/homeassistant.rs:75-79`) แสดง `******` ตลอดไป และไม่ถูกนับใน `missing_entities` เพราะฟังก์ชันนั้นวนเฉพาะ id ที่อยู่ในรายการ (`src/state.rs:555-572`). ไม่มี test จับ. `CLAUDE.md:50` เขียนว่าจุดนี้ "picks it up automatically" ซึ่งไม่จริง.

**M3. ยืนยัน, กลาง. โค้ดตายและของซ้ำ.**
- `impl From<&Entities> for EntityAvailability` 49 บรรทัด ไม่มีผู้เรียก (`src/state.rs:83-131`). `derive(Default)` บน struct เดียวกันก็ไม่ถูกใช้.
- `AppState.consecutive_failures` ถูกเขียนแต่ไม่ถูกอ่าน.
- `last_fetch` ซ้ำกับ `last_update`.
- Dependency `serde_json` ไม่ถูกใช้ใน `src/` (`Cargo.toml:16`).
- Header `Content-Type` บน GET (`src/homeassistant.rs:57`).

**M4. ยืนยัน, กลาง. ค่าและ flag อยู่คนละ struct.**
`PowerData` มี 47 field. `EntityAvailability` มี flag 40 ตัว. ทั้งสองต้องตรงกันด้วยมือ. `src/ui.rs` อ่าน flag 36 ตัว. อีก 4 ตัวไม่ถูกอ่าน: 3 ตัวเป็นของ sensor ที่ไม่ถูกแสดง (X13) และ `inverter_status` ซึ่ง UI ตัดสินจาก string sentinel แทน (Z9). ส่วน Z1, Z3 และ Z5 คือจุดที่อ่านค่าโดยไม่อ่าน flag.

**M5. ยืนยัน, กลาง. `src/ui.rs` ยาว 1,671 บรรทัดและไม่มี test.**
`render` อ่านนาฬิกาจริง (`src/ui.rs:298-316`) ผลลัพธ์จึงไม่คงที่ระหว่างการรัน. แต่ละแถวถูกเขียนมือ 4 statement ต่อ sensor.

**M6. ยืนยัน, กลาง. Main loop รวมสามหน้าที่.**
`src/main.rs:95-175` รับ input, แก้ state และส่ง command ในที่เดียว จึง test ไม่ได้โดยไม่มี terminal. สถานะการเชื่อมต่อกระจายอยู่ใน 6 field ของ `AppState` กับตัวแปร local 3 ตัวใน fetch task.

**M7. ยืนยัน, กลาง. เอกสารไม่ตรงกับโค้ด.**
- `CLAUDE.md:50` สองจุด: เรื่อง `configured_entity_ids` (M2) และการให้ดูแล `From<&Entities>` ที่ไม่มีใครเรียก.
- `CLAUDE.md:41` บอกว่า prune ตาม wall-clock time. โค้ดใช้ `Instant` ซึ่งเป็น monotonic (`src/state.rs:337`).
- `MISSING_SENSORS.md:119` อ้างฟังก์ชัน `update()` ที่ไม่มีอยู่.
- `emon-tui.png` เป็น UI ของ v0.1.0.

**M8. ยืนยัน, ต่ำ. Error และ sentinel เป็น string.**
`Result<FetchOutcome, String>` และ `"Unknown"` (Z9).

**M9. ยืนยัน, ต่ำ. ชื่อไม่ตรงหน้าที่.**
`render_reserved_space` วาดการ์ด SUMMARY & STATISTICS (`src/ui.rs:1203`).

**M10. ยืนยัน, กลาง. เลข version ไม่ขยับ.**
`Cargo.toml` ยังเป็น 0.1.0 ขณะที่ working tree เปลี่ยน +2,516/−1,520 บรรทัดใน 12 ไฟล์.

## 9. Performance

คืนนี้ไม่ได้วัดอะไร. ทุกข้อเป็นการอนุมานจากโค้ด. ต้องวัดก่อนตัดสินใจลงแรง.

**E1. ยืนยันจากโค้ด, ขนาดผลกระทบยังไม่ได้วัด, กลาง. ดึง `/api/states` ทั้งก้อนทุกรอบ.**
`src/homeassistant.rs:70-79` deserialize ทุก entity เป็น `Vec` แล้วค่อยกรอง. โหมด realtime ทำได้ถึง 10 request ต่อวินาที. `README.md:80` เตือนเรื่องนี้ไว้แล้ว.

**E2. ยืนยันจากโค้ด, ตัวเลขเป็นค่าประมาณ, กลาง. History เก็บ snapshot เต็มต่อหนึ่งตัวอย่าง.**
`src/state.rs:282, 330`. เพดานคือ 50,000 ตัวอย่าง (`src/state.rs:16`). หนึ่งตัวอย่างมี `f64` 40 ตัว, `String` 5 ตัว, `bool` 40 ตัว และ `Instant`. ประมาณได้ 0.6 ถึง 0.75 kB ต่อตัวอย่างรวม heap ของ string หรือ 30 ถึง 37 MB ที่เพดาน. กราฟใช้แค่ตัวเลข 3 ตัวกับเวลา.

**E3. ยืนยัน, ต่ำ. Allocation ต่อ fetch.**
Clone ของ `last_good` ทั้งก้อน (`src/state.rs:421`) และสร้าง `HashSet` ของ id ใหม่ 44 string (`src/state.rs:450`).

**E4. ยืนยัน, ต่ำ. งานต่อ frame ที่ 10 frame ต่อวินาที.**
วาดใหม่ทั้งจอ, สร้าง string ประมาณ 60 ตัว และ fold ทั้ง history เพื่อหาค่าต่ำสุด (`src/ui.rs:547-551`).

**E5. สงสัย. ไม่มีการบีบอัด response.**
Feature `gzip` ของ reqwest ไม่ได้เปิด (`Cargo.toml:14`).

**E6. สงสัย. วาดจอ 10 ครั้งต่อวินาทีแม้ไม่มีอะไรเปลี่ยน.**
มีผลต่อ CPU และแบตเตอรี่ของ laptop.

## 10. Test coverage

| ส่วน | มี test |
|---|---|
| `parse_entity_value`, `parse_entity_date`, `prune_expired`, `enforce_entry_cap`, `backoff_delay`, `clock_jump_detected`, `is_invalid_state`, `live_state`, `unavailable_entities` | มี (22) |
| `parse_duration`, กฎของ `validate`, `normalize`, accessor 3 ตัว | มี (20) |
| การ map 44 field ใน `fetch_power_data` และการถือค่าของ sensor บังคับ | ไม่มี |
| `AppState::apply`, `handle_clock_jump` | ไม่มี |
| `configured_entity_ids` | ไม่มี |
| `run_fetch_loop`: จังหวะเวลา, pause, refresh, backoff | ไม่มี |
| `get_all_states`: status code, redirect, timeout, JSON เสีย | ไม่มี |
| `load_config_at`, `create_default_config`, สิทธิ์ไฟล์ | ไม่มี |
| Template เริ่มต้น parse ได้และตรงกับ `config.toml.example` | ไม่มี |
| `format_duration_display`, `get_history_time_unit`, `parse_duration_parts` | ไม่มี |
| `src/ui.rs` ทั้งไฟล์ | ไม่มี |
| การจัดการปุ่มและการคืนสภาพ terminal ใน `src/main.rs` | ไม่มี |

ผลรันล่าสุดบนเครื่องพัฒนาคือวันที่ 2026-12-17: `cargo test --locked` ผ่าน 42 ตัว, `cargo clippy` แบบ `-D warnings` ไม่มีคำเตือน, `cargo fmt --check` ผ่าน. ไฟล์ source ไม่เปลี่ยนตั้งแต่ 2026-07-24. Remote ไม่มีบันทึก workflow run ให้ตรวจ (S7).
