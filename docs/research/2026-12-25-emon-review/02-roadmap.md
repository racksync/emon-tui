# Roadmap: P0, P1, P2

เอกสารนี้จัดลำดับงานจาก finding ใน [01-findings.md](01-findings.md).

รหัส `P0-1` ถึง `P2-9` เป็นรหัสงาน. รหัสในคอลัมน์ "ปิด finding" ชี้กลับไปที่ 01. รหัส `RF0` ถึง `RF8` เป็นหน่วย refactor ใน [03-sensor-registry-design.md](03-sensor-registry-design.md). Finding ทุกตัวมีงานรองรับอย่างน้อยหนึ่งข้อ ยกเว้น T6 ซึ่งเป็นข้อเสนอและอยู่ในหัวข้อสุดท้าย.

## เกณฑ์จัดระดับ

- **P0** คือสิ่งที่ทำให้ตัวเลขบนจอผิด ทำให้ terminal ของผู้ใช้พัง หรือทำให้งานหาย. ต้องเสร็จก่อน release ใด ๆ ของ rework.
- **P1** คือโครงสร้างและ test ที่ทำให้การเพิ่มฟีเจอร์ปลอดภัย. ต้องเสร็จก่อนเพิ่ม sensor ใหม่.
- **P2** คือฟีเจอร์ใหม่.

ขนาดเป็นค่าประมาณ: S คือไม่เกินครึ่งวัน, M คือ 1 ถึง 2 วัน, L คือมากกว่านั้น.

## P0: ความถูกต้องและความปลอดภัยของ terminal

| # | งาน | ปิด finding | ขนาด | ตรวจว่าเสร็จด้วย |
|---|---|---|---|---|
| P0-1 | Commit งาน rework ที่ค้างใน working tree ลง branch แล้ว push | M10 | S | `git status` สะอาด และ branch อยู่บน remote |
| P0-2 | หาร 1000 ใน 3 แถว peak | U1 | S | Golden frame แสดง `17.80 kW` จาก state `17800` |
| P0-3 | ปิดค่า 0 ปลอม: gauge ของ SOC, ช่วงยังไม่มีข้อมูล, เส้น battery, Day/Night, สีเตือนบน `******` | Z1 ถึง Z5 | M | Golden frame ของกรณี battery ไม่ได้ config และกรณีก่อน fetch แรก ไม่มีเลข 0 ที่ไม่ได้มาจาก sensor |
| P0-4 | จำกัดอายุของค่าที่ sensor บังคับถือไว้ และแสดงเครื่องหมายว่าเป็นค่าที่ถือ | Z6, R8 | S | Test ของฟังก์ชัน pure: ค่าที่เก่ากว่าเพดานกลายเป็น unavailable |
| P0-5 | Test กัน `configured_entity_ids` หลุด | M2 | S | Test ล้มเมื่อเพิ่ม field ใน `Entities` แล้วไม่เพิ่มในรายการ |
| P0-6 | คืนสภาพ terminal ทุกทางออก: RAII guard และ handler ของ SIGTERM, SIGHUP | R1, R2 | S | `kill -TERM` แล้ว shell ใช้งานได้ปกติ |
| P0-7 | ตรวจจับ fetch task ที่ตาย | R3, R4 | S | Test: channel ปิดแล้ว state เปลี่ยนเป็น error ที่มองเห็น |
| P0-8 | แยก error ของ auth: หยุด retry ถี่ และ popup บอกตรงตามชนิด | R5 | M | Test: 401 ไม่ถูก retry ตามรอบปกติ และข้อความไม่ใช่ "CONNECTION ERROR" |
| P0-9 | Config เริ่มต้นมาจาก `config.toml.example` ไฟล์เดียวด้วย `include_str!` | C6, S5 | S | Test: ข้อความที่เขียนตอนรันครั้งแรกเท่ากับไฟล์ example และ parse ได้ |
| P0-10 | แก้เอกสารให้ตรงโค้ด: `CLAUDE.md:41, 50`, `MISSING_SENSORS.md:119`, ขนาดขั้นต่ำใน `README.md` | M7, X1 | S | อ่านทวนเทียบโค้ด |

P0-1 มาก่อนทุกข้อ. งานนี้อยู่ใน working tree ที่เดียวมา 5 เดือน และทุกข้อที่เหลือต้องมีฐานที่ commit แล้วเพื่อให้ review เป็นชิ้นเล็กได้.

ก่อน push งาน source ต้องตัดสินใจเรื่อง entity id เฉพาะไซต์ใน template เริ่มต้น (S5) เพราะ remote เป็น public. ทางที่ตรงที่สุดคือทำ P0-9 เป็น commit แรก. หลังจากนั้น template ในโค้ดจะไม่มี id เหล่านั้นอีก.

P0-2 เป็นการแก้อาการ. Root cause คือ U2 ซึ่งอยู่ใน P1-4.

## P1: โครงสร้างและ test

| # | งาน | ปิด finding | ขนาด | ขึ้นกับ | หน่วยใน 03 |
|---|---|---|---|---|---|
| P1-1 | Pin พฤติกรรมปัจจุบัน: แยก `snapshot_from_states` เป็นฟังก์ชัน pure, ฉีดเวลาเข้า `render`, เพิ่ม golden frame ด้วย `TestBackend` | M5 และตารางในหมวด 10 | M | P0-1 | RF0 |
| P1-2 | `StateSource` trait, source จำลอง และ flag `--demo` | M6 | M | P1-1 | RF1 |
| P1-3 | ลบของตาย: `From<&Entities>`, `consecutive_failures`, `last_fetch`, `serde_json`, `allow` ที่ไม่จำเป็น. เปลี่ยนชื่อ `render_reserved_space` | M3, M9, C9, X6 | S | P1-1 | RF2 |
| P1-4 | Sensor registry และชนิด `Reading`. อ่าน `unit_of_measurement` แล้วแปลงหน่วยที่ขอบระบบ. Label ของแถวมาจาก registry | M1, M2, M4, T8, U2, U9, Z7, Z8, Z9, X9 | L | P1-1, P1-3 | RF3 ถึง RF7 |
| P1-5 | `FetchError` แบบมีชนิด และ state machine ของการเชื่อมต่อ. Reducer สำหรับ key event. Connect timeout แยกจาก timeout รวม | R5, R11, R12, R15, M6, M8 | M | P1-2 | |
| P1-6 | รวม refresh ที่ซ้อนกัน. Resume แล้ว fetch ทันที. Clock jump สั่ง fetch และทิ้งผลของ request ที่ค้างข้ามการ sleep. Backoff ไม่สั้นกว่า interval | R6, R7, R8, R9, R10 | S | P1-5 | |
| P1-7 | แกน X ตามเวลาจริงพร้อมช่องว่าง. Decimation แบบ min/max ต่อ bucket. แกน Y เลือก step เองและไม่ผูกกับกำลัง PV. Trend ที่มี dead band | R13, R14, U3, U4, U6, U7, X11 | M | P1-4 | |
| P1-8 | Layout ตามขนาดจอ: โหมด compact สำหรับ 80×24, overlay รายละเอียด sensor, ตาราง scroll ได้, popup ที่ตัดคำยาวได้ | X1 ถึง X5, X10, R12 | L | P1-1 | |
| P1-9 | เข้ม config: key ที่ไม่รู้จัก, id ว่าง, parse URL, `-c` ที่ไม่มีไฟล์ให้ error, parser ของ duration ตัวเดียว, ชื่อ key ที่มีหน่วยพร้อม alias ของชื่อเดิม, ชนิด `Secret` สำหรับ token, ปรับสิทธิ์ directory | C1 ถึง C5, C7, U5, S1, S2, S4 | M | P1-4 | |
| P1-10 | Release 0.2.0: ขยับ version, workflow รุ่นใหม่รันครั้งแรกผ่าน PR, ผล `cargo audit`, screenshot ใหม่จาก `--demo`, อัปเดต tap | M7, M10, S7, S8 | M | ทุกข้อของ P0 | |

P1-4 เป็นงานหลักของรอบนี้. รายละเอียดอยู่ใน 03.

P1-2 ถูกดึงมาไว้ต้น ๆ เพราะทุกข้อหลังจากนั้นใช้ `--demo` ตรวจผลบนจอจริงได้โดยไม่ต้องต่อ Home Assistant.

## P2: ฟีเจอร์ใหม่

| # | งาน | ปิด finding | ขึ้นกับ |
|---|---|---|---|
| P2-1 | Page: Overview, Energy, Cost, Strings, Diagnostics | T5, X3, X13 | P1-8 |
| P2-2 | Sensor ของ TOU และ cost 17 ตัว แบบแสดงผลอย่างเดียว. ยืนยันรายการที่อาจซ้ำก่อนเพิ่ม | T1 ถึง T4, T7 | P1-4, P2-1 |
| P2-3 | Sensor ของ inverter string 12 ตัว (`MISSING_SENSORS.md:27-44`) | ไม่มี finding โดยตรง | P1-4, P2-1 |
| P2-4 | อายุต่อ sensor จาก `last_updated` | Z6 | P1-4 |
| P2-5 | ทางดึงข้อมูลที่เบากว่า: WebSocket `subscribe_entities` หรือ `/api/template`. History แบบกะทัดรัด. วาดจอเฉพาะเมื่อมีการเปลี่ยน | E1 ถึง E6 | P1-2 |
| P2-6 | Theme: fallback 256 สี, `NO_COLOR`, พื้นหลังสว่าง, สัญลักษณ์ประกอบสีเตือน | X7, X8, X12 | P1-8 |
| P2-7 | ตั้งค่าได้: เครื่องหมาย battery power, scale ของ load, threshold ของแรงดัน อุณหภูมิ และกระแส, timezone ของระบบเป็นค่า default | U3, U8, C8 | P1-9 |
| P2-8 | โหมดปิดบัง URL และ path สำหรับถ่าย screenshot | S6 | ไม่มี |
| P2-9 | ทางเลือกเก็บ token นอกไฟล์ config และคำเตือนเมื่อใช้ `http://` กับ host นอกวง LAN | S3 | P1-9 |

## ลำดับที่แนะนำ

1. P0-1 พร้อม P0-9.
2. P1-1 และ P1-2. ได้ตาข่ายนิรภัยและเครื่องมือดูผลก่อนแก้พฤติกรรม.
3. P0-2 ถึง P0-8 และ P0-10. แต่ละข้อเริ่มจาก test ที่ล้ม แล้วตามด้วยการแก้.
4. P1-3 แล้ว P1-4.
5. P1-5 ถึง P1-9.
6. P1-10. ออก `v0.2.0-rc.1` ก่อน แล้วค่อยออก `v0.2.0`.
7. P2 ตามที่ต้องการใช้จริง.

ลำดับนี้ย้าย P1-1 และ P1-2 ขึ้นก่อนงาน P0 ส่วนใหญ่. เหตุผลคือ P0-3 แตะ `src/ui.rs` ซึ่งไม่มี test เลย. ถ้าแก้ก่อนมี golden frame จะไม่มีอะไรบอกว่าแก้จุดหนึ่งแล้วอีกจุดพัง.

## สิ่งที่แนะนำว่าไม่ควรทำ

- ไม่ควรเพิ่ม sensor ของ TOU หรือ cost ด้วยโครงสร้างปัจจุบัน. ต้นทุนคือประมาณ 300 จุดแก้ด้วยมือ (T8) และ bug ตระกูล Z จะแสดงค่าไฟเป็น `0.00` (T4).
- ไม่ควรให้ emon คำนวณค่าไฟเอง (T6). Home Assistant เป็นเจ้าของ tariff อยู่แล้ว.
- ไม่ควรทำ WebSocket ก่อนวัด. ต้องมีตัวเลข byte ต่อรอบและ CPU ของ Home Assistant จากทางปัจจุบันก่อน เพื่อรู้ว่าคุ้มกับ dependency ใหม่หรือไม่.
- ไม่ควรทำหน้าจอที่ผู้ใช้กำหนดเองทั้งหมดผ่าน config ในรอบนี้. Registry แก้ปัญหาที่มีอยู่จริงได้ด้วยงานน้อยกว่ามาก และต่อยอดเป็นแบบนั้นได้ภายหลัง.
- ไม่ควรออก release จาก `main` ปัจจุบันซ้ำ. `main` ยังมี U1 และไม่มีการแก้ของ rework.
