# รายงานตรวจ EMON และแผน refactor

วันที่ 2026-12-25

เป้าหมายของรายงานชุดนี้คือให้เจ้าของ repo ตัดสินใจได้ว่าจะทำอะไรกับ emon-tui ต่อ โดยไม่ต้องอ่านโค้ดเองทั้งหมด. งานรอบนี้เป็น research และ design เท่านั้น. ไม่มีการแก้ source ไม่มีการ build หรือรัน test และไม่ได้ต่อ Home Assistant.

รายงานจัดทำโดย Claude (AI) ตามคำสั่งของเจ้าของ repo. ยังไม่มีผู้ตรวจคนที่สอง.

## สรุป

1. **งาน rework ยังไม่ถูก commit.** Working tree ต่างจาก `main` อยู่ +2,516/−1,520 บรรทัดใน 12 ไฟล์ และไฟล์ source ไม่เปลี่ยนตั้งแต่ 2026-07-24. งานนี้จึงมีอยู่ที่เดียวมา 5 เดือน (M10).
2. **มีตัวเลขบนจอที่ผิด.** แถว peak 3 แถวแสดงค่าเกินจริง 1,000 เท่า (U1). Gauge ของ SOC แสดง `0%` เมื่อไม่มี sensor (Z1). Sensor บังคับที่ตายแล้วยังแสดงค่าเก่าเหมือนค่าสดได้ไม่จำกัดเวลา (Z6).
3. **Terminal ของผู้ใช้พังได้.** การออกด้วย error หรือโดน `kill` ไม่คืนสภาพ terminal (R1, R2).
4. **Token ผิดถูก retry ตลอดไป** และ popup บอกว่าเป็นปัญหาการเชื่อมต่อ (R5).
5. **จอ 80×24 ถูกปฏิเสธ** และการ์ดสถิติซ่อนแถวเกือบครึ่งบนจอทั่วไป (X1, X3).
6. **เพิ่ม sensor หนึ่งตัวต้องแก้ 9 จุดในโค้ด** และจุดที่ compiler ไม่บังคับจะพลาดแบบเงียบ (M1, M2).
7. **TOU และ cost 17 ตัวยังไม่มี.** โครงสร้างวันนี้รับข้อความและสกุลเงินไม่ได้ และไม่มีที่บนจอ (T1 ถึง T5).
8. **`src/ui.rs` 1,671 บรรทัดไม่มี test** และ workflow รุ่นใหม่ยังไม่เคยรันบน remote (M5, S7).

ข้อเสนอ: commit งานที่ค้างก่อน. สร้าง golden frame และโหมด `--demo` เป็นตาข่ายนิรภัย. แก้ P0. ทำ sensor registry. แล้วจึงเพิ่ม sensor ใหม่.

รายงานมี 87 รายการ: ยืนยัน 75, สงสัย 11, ข้อเสนอเชิงออกแบบ 1. ระดับสูงมี 11 รายการ. นับซ้ำได้ด้วยคำสั่งนี้:

```bash
grep -cE '^\*\*[A-Z][0-9]+\. ' docs/research/2026-12-25-emon-review/01-findings.md
```

## เอกสารในชุดนี้

| ไฟล์ | เนื้อหา |
|---|---|
| [01-findings.md](01-findings.md) | ฟีเจอร์ปัจจุบัน และจุดอ่อน 10 หมวด พร้อมตำแหน่งโค้ดและสถานะยืนยันหรือสงสัย |
| [02-roadmap.md](02-roadmap.md) | งาน P0, P1, P2 ลำดับที่แนะนำ และสิ่งที่แนะนำว่าไม่ควรทำ |
| [03-sensor-registry-design.md](03-sensor-registry-design.md) | Design ที่ลดจุดแก้เมื่อเพิ่ม sensor และแผน 9 หน่วย RF0 ถึง RF8 |
| [04-test-and-rollback-plan.md](04-test-and-rollback-plan.md) | Test 6 ชั้นที่รัน offline ได้ และ rollback plan |
| [decision-log.tsv](decision-log.tsv) | บันทึกการตัดสินใจของรอบนี้ หนึ่งแถวต่อหนึ่งการตัดสินใจ. `ts` คือเวลาของคำสั่งที่ให้หลักฐานของแถวนั้น. สองแถวสุดท้ายใช้เวลาที่เขียนไฟล์ |

## ขอบเขตและวิธีตรวจ

- สิ่งที่ตรวจคือ working tree รวมการแก้ที่ยังไม่ commit บนฐาน commit `463d840` ของ `main`.
- อ่านไฟล์ source ทั้ง 5 ไฟล์ครบทุกบรรทัด รวม 3,873 บรรทัด. อ่าน workflow ทั้งสองรุ่น, `Cargo.toml`, `README.md`, `MISSING_SENSORS.md`, `CLAUDE.md`, `config.toml.example` และดูภาพ `emon-tui.png`.
- ไม่ได้ทำ: build, test, clippy, รันโปรแกรม, ต่อ Home Assistant.
- ผลรันล่าสุดบนเครื่องพัฒนาคือวันที่ 2026-12-17: test ผ่าน 42 ตัว, clippy ไม่มีคำเตือน, fmt ผ่าน.
- เลขบรรทัดในรายงานอ้างไฟล์ตาม SHA-256 ด้านล่าง. Branch ที่เก็บรายงานนี้อาจมีไฟล์ source รุ่นเก่ากว่า.
- รายงานไม่มี token, URL จริง, entity id เฉพาะไซต์ หรือ path บนเครื่อง.

## ไฟล์ที่ตรวจ

สร้างซ้ำได้ด้วย `shasum -a 256 <ไฟล์>`.

```
32b07ea6c8f93218274fd185b801e9f3f74c068bede7d7f7a09b950b5b2db88d  src/config.rs
48e6760c510ecec045b6267565d7700b11a9b174477eed8b7b83f388fe4a68f9  src/homeassistant.rs
ded9bd7eb0763c30e9a3f9b9b5173702febf45974aad20e2c5bbad6bcf3dbf5d  src/main.rs
ec7ca7b958a3bb2d40acf13f95f091156977a2df0d50441d207fba8417966cf6  src/state.rs
5f3311e6d612a8cb2ac31991ac7c0821dd6996189eb83e6e2b9adb5d593be734  src/ui.rs
28bb3d0a19b82089cdfc7dcbc58c40f8ef0a54aaebb8ad64449935e0e019c640  CLAUDE.md
5d86fceca08999c8ae4c7f95816a792f4f689aa19ab07eda7e0f900da963cc48  README.md
5e3a26cf37ba54ec4a3a55f5bed0f16086df3470217464a7583d29d6444674c2  MISSING_SENSORS.md
5ca7310495333eee6156edafcb7b213e93b84d68bfdcf5062ce842f0d214dc1a  Makefile
e39ee7202ea0b25448907787dac75ae8abe6722652b4d387d2bfdeff17988726  .gitignore
27abd52cf5a83633f26ed2c0b57014952f013e0ce3b853e4f74b78649a2bdfbe  .github/workflows/release.yml
105c2e1187c06ded5355dc565c62aa5e609ffddafd5f66f461bcf336fa6f8f02  .github/workflows/rust.yml
7bb0c0504601bf524c28f17b44f21bfd53f9db0bafc2ef027c2dbe8d68f85fd3  Cargo.toml
593ac30e8fd2231bfe3d6ef111b02ed1bb4c03ce72b7fa4a78aab8198393fe29  Cargo.lock
9840ba43f8ba7443f3aedf1ec138ac7e8fa45212fbbc3c87797cd47b6fb3b0bb  config.toml.example
```

## Skill ของ PStack ที่ใช้

ทุกตัวถูกอ่านเต็มไฟล์ในรอบนี้.

| Skill | ใช้ทำอะไรในรายงาน |
|---|---|
| `poteto-mode` | จุดเริ่ม. เลือก playbook และกำหนดรูปแบบการรายงาน |
| playbook `investigation` | งานอ่านอย่างเดียว ผลลัพธ์เป็นคำอธิบายพร้อมตำแหน่งโค้ด |
| playbook `multi-phase-plan` | แผนคือผลงาน ไม่ลงมือทำ. รูปแบบช่อง unit, live, perf ต่อหน่วยงาน |
| playbook `refactoring` | ลำดับ pin, ตั้งชื่อโครงสร้าง, ลบก่อนเพิ่ม, ขยับทีละขั้น |
| playbook `autonomous-run` | กำหนดเงื่อนไขจบงานก่อนเริ่ม |
| `architect` | ร่างรูปทรงมากกว่าหนึ่งแบบก่อนเลือก (A, B, C ใน 03) |
| `blast-radius` | บันไดหลักฐานที่ใช้แยก "ยืนยัน" กับ "สงสัย" และข้อเท็จจริงเดียวที่ทำให้ปลอดภัย |
| `principle-model-the-domain` | Registry, `Reading` และ state machine ของการเชื่อมต่อ |
| `principle-fix-root-causes` | U1 สืบไปถึง U2. R1 สืบไปถึงการแยก setup กับ teardown |
| `principle-sequence-verifiable-units` | ลำดับ RF0 ถึง RF8 และ test ที่ล้มก่อนแก้ |
| `principle-type-system-discipline` | `EntityId`, `Reading`, `Secret`, การ parse ที่ขอบระบบ |
| `principle-boundary-discipline` | แปลงหน่วยและตรวจ config ที่ขอบ. แกนกลางเป็นฟังก์ชัน pure |
| `principle-subtract-before-you-add` | RF2 ลบของตายก่อน RF3 |
| `principle-migrate-callers-then-delete-legacy-apis` | RF4 และ RF5 ย้ายผู้ใช้และลบของเดิมในรอบเดียว |
| `principle-exhaust-the-design-space` | เทียบ 3 รูปทรงใน 03 ก่อนเลือก |
| `principle-outcome-oriented-execution` | เกณฑ์รับงานวัดที่ผล: diff ของ RF8 ต้องเป็น 3 บรรทัด |
| `principle-build-the-lever` | `--demo`, golden frame และ probe เป็นเครื่องมือที่ทุกหน่วยใช้ซ้ำ |
| `principle-never-block-on-the-human` | ทำต่อจนจบโดยไม่ถามกลางทาง. คำถามที่ต้องให้เจ้าของตัดสินรวมไว้ท้ายไฟล์นี้ |
| `principle-test-behavior-not-implementation` | หลักเขียน test ใน 04 |
| `principle-prove-it-works` | ช่อง live และ perf. การตรวจ hash ของรอบนี้ |
| `principle-laziness-protocol` | ไม่เลือกรูปทรง C. ใช้ `include_str!` แทน template ชุดที่สอง |
| `principle-foundational-thinking` | กำหนดรูปร่างข้อมูลก่อน. Test และ `--demo` มาก่อนฟีเจอร์ |
| `principle-redesign-from-first-principles` | ออกแบบหน่วยและ TOU เหมือนเป็นข้อกำหนดตั้งแต่ต้น |
| `principle-minimize-reader-load` | คำถาม macro หรือเขียนตรง |
| `principle-make-operations-idempotent` | การคืนสภาพ terminal ที่เรียกซ้ำได้ |
| `principle-experience-first` | ทำ layout ก่อนเพิ่ม sensor |
| `principle-encode-lessons-in-structure` | ใช้ test กันหลุดแทนการเขียนคำเตือนใน `CLAUDE.md` |
| `technical-writing`, `unslop` | รูปแบบการเขียนของเอกสารชุดนี้ |
| `show-me-your-work` | `decision-log.tsv` |

Skill ที่อ่านแล้วไม่ได้ใช้: `figure-it-out` เพราะมี playbook ที่ตรงกว่า และ `statechart` เพราะต้องติดตั้งเครื่องมือเพิ่ม ซึ่งรอบนี้ห้าม.

ข้อกำหนดของ `poteto-mode` ที่รอบนี้ไม่ได้ทำ:

- การ prototype เพื่อตอบคำถามแทนการถาม. รอบนี้ห้าม build. คำถามจึงถูกจดไว้ท้าย 03.
- การให้ model ของผู้ผลิตอื่นตรวจ decision log. รอบนี้ห้ามเปิด subagent เพิ่ม.

## สิ่งที่ยังไม่ได้พิสูจน์

| รายการ | พิสูจน์ด้วย |
|---|---|
| X2, X4, X5 และตัวเลขแถวของ X3: ผลของ layout ที่แต่ละขนาดจอ | Golden frame (ชั้น 4 ใน 04) |
| U6: label แกน Y เบียดกันในโค้ดปัจจุบัน | Golden frame |
| X7: สีและ emoji บน terminal แต่ละตัว | ตรวจด้วยมือข้อ 8 ใน 04 |
| U8: เครื่องหมายของ battery power กับ integration อื่น | ข้อมูลจากผู้ใช้ integration นั้น |
| R4: panic ใน fetch task ทำให้จอพัง | Test ที่บังคับ panic ใน source ปลอม |
| R9: popup แวบหลังเครื่องตื่น | ตรวจด้วยมือข้อ 4 ใน 04 |
| R11: timeout 5 วินาทีกับ instance ใหญ่ | วัดเวลาตอบของ `/api/states` จริง |
| S2: error ของ TOML พิมพ์บรรทัด token | Unit test ในชั้น 1 |
| E5, E6 และตัวเลขของ E1, E2 | probe-idle และ probe-rss ใน 03 |
| T7: sensor ที่อาจซ้ำใน `MISSING_SENSORS.md` | เจ้าของ repo ยืนยัน |
| การ refactor RF3 ถึง RF6 ไม่เปลี่ยนสิ่งที่ผู้ใช้เห็น | Golden frame จาก RF0 |
| `rust.yml` บน `main` เคยผ่านหรือไม่ | Remote ไม่มีบันทึก run ให้ดู. รู้ได้เมื่อ workflow รันครั้งถัดไป |

## คำถามที่รอเจ้าของ repo ตัดสิน

1. **Entity id ใน template เริ่มต้น (S5).** จะแทนด้วย id แบบทั่วไปจาก `config.toml.example` ก่อน push งาน source หรือไม่. รายงานแนะนำให้แทน (P0-9).
2. **ขนาดจอขั้นต่ำ (X1).** จะรองรับ 80×24 ด้วยโหมด compact หรือประกาศขั้นต่ำที่ใหญ่กว่าใน README.
3. **Key ที่ไม่รู้จักใน config (C1).** จะเป็น error ทันที หรือเตือนหนึ่ง release ก่อน.
4. **แหล่งข้อมูลของ TOU และ cost (T2).** Sensor กลุ่มนี้ต้องเป็น entity ใน Home Assistant ก่อน emon จึงจะอ่านได้.
5. **รายการที่อาจซ้ำ (T7).** ยืนยันว่ารายการ daily battery discharge energy ใน `MISSING_SENSORS.md:85` เป็นตัวเดียวกับ `day_battery_discharge` หรือไม่.
