# Test plan แบบ offline และ rollback plan

เอกสารนี้เป็นแผน. Test ทุกชั้นที่ระบุว่า offline ต้องรันได้โดยไม่มี Home Assistant และไม่มี network ภายนอก. รหัส finding เช่น R7 หรือ C4 ชี้ไปที่ [01-findings.md](01-findings.md). รหัส RF0 ถึง RF8 เป็นหน่วย refactor ใน [03-sensor-registry-design.md](03-sensor-registry-design.md).

## หลักที่ใช้เขียน test

- Test ยืนยันสิ่งที่ผู้ใช้ของโค้ดสังเกตได้: ค่าที่คืน, error ที่คืน, ข้อความบนจอ และ request ที่ server ได้รับ. ไม่ยืนยันตัวนับภายในหรือลำดับการเรียก helper.
- ค่าที่คาดหวังมาจาก requirement ไม่ใช่จากโค้ดที่กำลังทดสอบ. ตัวอย่าง: state `17800` หน่วย W ต้องแสดง `17.80 kW` เพราะ 17,800 W คือ 17.8 kW.
- Test ของ bug เริ่มจากล้มบนโค้ดปัจจุบัน แล้วค่อยแก้.
- Test ที่บอกว่า "ไม่เกิดขึ้น" ต้องมีคู่ที่แสดงว่าเกิดขึ้นได้. ตัวอย่าง: test ว่า 401 ไม่ถูก retry ต้องมาคู่กับ test ว่า timeout ถูก retry.

## Fixture

ห้าม commit ผลลัพธ์จริงของ `/api/states`. มันมี entity id, ชื่ออุปกรณ์ และ attribute ของบ้านจริง.

Fixture ทุกตัวเป็นข้อมูลสังเคราะห์:

- `tests/fixtures/states_small.json`: เขียนมือ ประมาณ 50 entity ใช้ id แบบทั่วไปชุดเดียวกับ `config.toml.example`. แต่ละ entity มีค่าไม่ซ้ำกัน เพื่อให้การสลับ field ถูกจับได้.
- Payload ขนาดใหญ่สำหรับวัด parse สร้างใน test เอง ไม่เก็บเป็นไฟล์.

## ชั้นของ test

### ชั้น 1: ฟังก์ชัน pure

ไม่มี I/O ไม่มีเวลาจริง.

| Test | ปิด finding |
|---|---|
| การ map 44 entity เป็น snapshot: แต่ละค่าไปถูกช่อง | M2, ตารางในหมวด 10 |
| `configured_entity_ids` มีครบทุก key ของ config | M2 |
| Sensor ที่ parse เป็นตัวเลขไม่ได้เป็น unavailable ไม่ใช่ `0.0` | Z7 |
| รายการ marker มีชุดเดียว และ `Invalid Date` เป็น unavailable | Z8 |
| ค่าที่ถือไว้ของ sensor บังคับหมดอายุตามเพดาน | Z6 |
| การแปลงหน่วย: W, kW, MW, Wh, kWh, MWh, °F, ไม่มีหน่วย, หน่วยผิดมิติ | U2 |
| Trend กับค่าลบ ค่าศูนย์ และค่าที่ไม่เปลี่ยน | U4 |
| Decimation แบบ min/max: peak ระหว่างตัวอย่างยังอยู่ และตัวอย่างล่าสุดอยู่เสมอ | X11 |
| Reducer ของ key event: help เป็น modal, popup กลืนปุ่มแรก, ปุ่ม quit ทำงานเสมอ | M6 |
| State machine ของการเชื่อมต่อ: 401 ไปสถานะหยุด, timeout ไปสถานะ retry, สำเร็จกลับ live | R5 |
| `wrap_text` กับคำยาวและตัวอักษรหลาย byte | X10 |
| Duration: `""`, `1.5h`, `0.4s`, ไม่มีหน่วย, ค่าลบ | C7 |
| Config: key ที่ไม่รู้จัก, id บังคับว่าง, URL ที่ parse ไม่ได้ | C1, C2, C3 |
| Config เริ่มต้น parse ได้ และ token placeholder ถูก `validate` ปฏิเสธ | C6 |
| `Debug` ของ struct ที่ถือ token ไม่มีค่า token | S1 |
| Error ของ TOML ที่ผิดบนบรรทัด token ไม่มีค่า token | S2 |

### ชั้น 2: fetch loop ด้วย source ปลอม

ใช้ `StateSource` ปลอมที่บันทึกเวลาของทุก request และ `tokio::time::pause()` เพื่อเลื่อนเวลาเอง. ต้องเพิ่ม feature `test-util` ของ tokio ใน `dev-dependencies`.

| สถานการณ์ | ผ่านเมื่อ |
|---|---|
| เริ่ม task | request แรกเกิดที่เวลา 0 |
| Source สำเร็จตลอด, interval 5 วินาที | request ห่างกัน 5 วินาที |
| Source ล้มเหลวต่อเนื่อง | ระยะห่างเป็น 10, 20, 30, 30 วินาที |
| ส่ง `SetPaused(true)` | ไม่มี request ใหม่หลังจากนั้น |
| ส่ง `SetPaused(false)` | มี request ทันที (พฤติกรรมใหม่, R7) |
| ส่ง `Refresh` 20 ครั้งระหว่าง request เดียว | มี request เพิ่มแค่ 1 ครั้ง (พฤติกรรมใหม่, R6) |
| Source คืน error ชนิด auth | ไม่มี request ตามรอบปกติอีก (พฤติกรรมใหม่, R5) |
| ปิด channel ฝั่ง UI | Task จบ |

### ชั้น 3: HTTP บน loopback

`HomeAssistant` ตัวจริงยิงไปที่ `TcpListener` บน `127.0.0.1:0` ซึ่งตอบ response ที่เตรียมไว้. ไม่ใช้ DNS และไม่ออกนอกเครื่อง. Timeout ของ client ต้องตั้งได้จาก test เพื่อไม่ต้องรอ 5 วินาทีจริง.

| Response | ผ่านเมื่อ |
|---|---|
| 200 พร้อม `states_small.json` | ได้ map เฉพาะ id ที่ขอ และ header `Authorization` มี Bearer token |
| 401 | Error เป็นชนิด auth |
| 500 | Error เป็นชนิด HTTP พร้อม status |
| 302 ไปยัง listener ตัวที่สอง | Error คืนมา และ listener ตัวที่สองได้รับ 0 connection |
| Body ช้ากว่า timeout | Error เป็นชนิด timeout |
| JSON ไม่ครบ | Error เป็นชนิด parse |

แถว 302 คือ test ของคุณสมบัติด้านความปลอดภัยที่มีอยู่แล้ว: token ต้องไม่ถูกส่งตาม redirect.

### ชั้น 4: golden frame

`render_at` วาดลง `TestBackend` แล้วเทียบกับไฟล์ข้อความใน `tests/golden/`. เวลาถูกฉีดเข้าไป ผลจึงคงที่.

สถานะ: ก่อน fetch แรก, live ครบทุก sensor, sensor ไม่บังคับขาด, sensor บังคับถือค่าไว้, popup error, pause, help, error ชนิด auth.

ขนาดจอ: 60×25, 80×24, 100×30, 120×40, 160×50, 200×75.

Test เพิ่มอีกหนึ่งตัววนทุกขนาดตั้งแต่ 1×1 ถึง 220×80 กับ 4 สถานะ แล้วยืนยันแค่ว่าไม่ panic. Test ตัวนี้ปิดความเสี่ยงของ layout ที่ขนาดแปลก ๆ ด้วยต้นทุนต่ำ.

Golden frame ปิดสถานะ "สงสัย" ของ finding X2, X3, X4, X5 และ U6 ได้ทั้งหมด เพราะมันแสดงว่าที่แต่ละขนาดจอเห็นอะไรจริง.

### ชั้น 5: config และ filesystem

รันใน directory ชั่วคราว. ฟังก์ชันที่ทดสอบรับ path ของ directory เป็น argument. ไม่แก้ `HOME` เพราะ environment variable ใช้ร่วมกันทั้ง process และ test รันขนานกัน.

| สถานการณ์ | ผ่านเมื่อ |
|---|---|
| รันครั้งแรก | ได้ไฟล์สิทธิ์ 0600 ใน directory 0700 และเนื้อหาเท่ากับ `config.toml.example` |
| มีไฟล์สิทธิ์ 0644 อยู่แล้ว | ไฟล์ถูกปรับเป็น 0600 |
| มี directory สิทธิ์ 0755 อยู่แล้ว | Directory ถูกปรับเป็น 0700 (พฤติกรรมใหม่, S4) |
| `-c` ชี้ไฟล์ที่ไม่มี | ได้ error และไม่มีไฟล์ถูกสร้าง (พฤติกรรมใหม่, C4) |
| เหลือไฟล์ `.toml.tmp` จากรอบก่อน | รอบใหม่สำเร็จและไฟล์สุดท้ายมีสิทธิ์ 0600 |

### ชั้น 6: ตรวจด้วยมือ

เจ้าของ repo เป็นคนรัน. สามข้อแรกใช้ `--demo` ได้. ที่เหลือต้องมี Home Assistant.

| # | ขั้นตอน | ผ่านเมื่อ |
|---|---|---|
| 1 | รัน `emon --demo` แล้ว `kill -TERM <pid>` จากอีก shell | Prompt กลับมา พิมพ์แล้วเห็นตัวอักษร และ `stty -a` แสดง `icanon` กับ `echo` |
| 2 | รัน `emon --demo` แล้วย่อจอเป็น 80×24 | เห็นโหมด compact ไม่ใช่ข้อความ "Terminal too small" |
| 3 | รัน `emon --demo` แล้วกด `r` ค้าง 3 วินาที | ตัวนับ request ของ demo source เพิ่มไม่เกิน 2 |
| 4 | ปิดฝาเครื่อง 60 วินาทีแล้วเปิด | สถานะกลับเป็น LIVE ภายในหนึ่ง interval, กราฟเริ่มใหม่หรือมีช่องว่าง และไม่มี popup ค้าง |
| 5 | Restart Home Assistant ขณะ emon รัน | เห็น RECONNECTING แล้วกลับเป็น LIVE เองโดยไม่ต้องกดปุ่ม |
| 6 | ใส่ token ผิดแล้วรัน 5 นาที | Popup บอกว่าเป็นปัญหา token และ log ของ Home Assistant มี login ล้มเหลวไม่เกิน 3 ครั้ง |
| 7 | ปิด Wi-Fi 2 นาทีแล้วเปิด | ค่าของ sensor บังคับมีเครื่องหมายว่าถือไว้ แล้วกลับเป็นค่าสด |
| 8 | รันบน Terminal.app และ iTerm2 | Gauge อ่านได้ และ label ไม่เหลื่อม |

## CI

- Workflow `rust.yml` รันเมื่อ push เข้า `main` หรือเปิด PR เข้า `main`. Remote ไม่มีบันทึก run ให้ดูในวันที่ 2026-12-25 (finding S7). Workflow รุ่นใหม่จะรันครั้งแรกเมื่อเปิด PR แรกของงาน rework. ให้ถือการรันครั้งนั้นเป็นงานหนึ่งชิ้นที่ต้องอ่านผลทุก job ไม่ใช่ขั้นตอนอัตโนมัติ.
- Test ทุกชั้นตั้งแต่ 1 ถึง 5 ต้องผ่านด้วย `cargo test --locked` บน `ubuntu-latest` ซึ่งเป็น runner ที่ workflow ใช้. Test ของสิทธิ์ไฟล์ใช้ `#[cfg(unix)]`.
- ถ้าใช้ snapshot library สำหรับ golden frame ให้ตั้ง CI ไม่ให้รับ snapshot ใหม่เอง.

## Rollback plan

### โค้ด

- หน่วยงานหนึ่งหน่วยคือ PR หนึ่งตัว. Revert ด้วย `git revert <sha>` ของ PR นั้น.
- RF0 ถึง RF6 ไม่เปลี่ยนสิ่งที่ผู้ใช้เห็น. Golden frame ที่เปลี่ยนโดยไม่ได้ตั้งใจคือสัญญาณให้ revert.
- การแก้ P0 แต่ละข้อมี test ของตัวเอง. Revert ข้อใดข้อหนึ่งไม่กระทบข้ออื่น.

### Release

1. ออก `v0.2.0-rc.1` ก่อน. Workflow ใน working tree ทำเครื่องหมาย prerelease ให้ tag ที่มี `rc`.
2. ติดตั้งจาก tarball ของ prerelease แล้วใช้งานจริงอย่างน้อยหนึ่งสัปดาห์ รวมการ sleep และ wake.
3. ออก `v0.2.0` แล้วจึงอัปเดต formula ใน tap.
4. ถ้าต้องถอย: revert commit ของ formula ใน tap ให้ชี้กลับไปที่ `v0.1.0`. Asset ของ `v0.1.0` ยังอยู่บนหน้า release: tarball 2 ไฟล์กับ `checksums.txt` (ตรวจ 2026-12-25).
5. ไม่ลบและไม่ย้าย tag ที่ push แล้ว. แก้ด้วยการออก version ถัดไป.

### Config ของผู้ใช้

- ชื่อ key ไม่เปลี่ยน. Binary รุ่นเก่าอ่าน config ที่ใช้กับรุ่นใหม่ได้ และกลับกัน.
- กฎที่เข้มขึ้นของ key ที่ไม่รู้จักอาจทำให้ config ที่มี key สะกดผิดเปิดไม่ได้. ข้อความ error ต้องบอกชื่อ key และ path ของไฟล์. ถอยได้ด้วยการลง binary รุ่นก่อนโดยไม่ต้องแก้ config.
- emon ไม่เก็บข้อมูลถาวร. History อยู่ในหน่วยความจำ จึงไม่มีข้อมูลให้ migrate กลับ.

### Branch สำรองของรอบนี้

Branch ที่ขึ้นต้นด้วย `backup/2026-12-25-` ถูกสร้างจาก commit `463d840` ของ `main` โดยไม่แตะ `main`, index หรือ working tree. ลบได้โดยไม่มีผลต่องาน:

```bash
git branch -D <branch>
git push origin --delete <branch>
```
