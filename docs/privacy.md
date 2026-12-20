# Privacy policy

**NuViewer** - published by **Noobcyborg studio**. Last updated: **2026-12-20**.

NuViewer is a desktop program for Windows. This page says what it does with your data, in plain words.

## Nothing is collected

NuViewer does not collect, send, sell or share any personal data. There are no accounts and no sign-up, no advertising, no tracking, and no third-party analytics. No crash report, usage statistic or update check leaves your PC. The programs' own code has no network code: no networking library is linked and no socket is opened.

## What is stored on your PC

All of it stays on your PC as ordinary files:

- **Settings**: `%APPDATA%\NuViewer\settings.ini`.
- **The programs' own state**: `%APPDATA%\NuViewer` - `gallery.ini` (NuGallery: the folder shown last, which is a file path, and the view: sort order, columns, and where the search looks - never the words you searched for), `window.ini`, `window-nuimporter.ini` and `<program>.window.ini` (window place and size), plus `%LOCALAPPDATA%\NuViewer\nuquick-pos.txt` (NuQuick's window place).
- **Presets, languages and plug-ins**: `%APPDATA%\NuViewer\presets` (NuEditor presets), `lang` (language files you add), `plugins` (the plug-in folder: programs you put there yourself), `live2d` (a Live2D DLL you copy there).
- **Thumbnails and other caches** (drawn web pages, unpacked archives, video proxies, converted 3D models, rendered MIDI): `%LOCALAPPDATA%\NuViewer` - Settings can move the cache folder to another drive.
- **Kept originals (undo)**: `%LOCALAPPDATA%\NuViewer\undo` - a copy of the picture before it is rewritten (rotation, a burned-in edit, a quick edit) and the journal that lists them (file paths); picture copies, pruned after a week.
- **Collections**: `%LOCALAPPDATA%\NuViewer\collections` - plain lists of file paths.
- **Background work**: `%LOCALAPPDATA%\NuViewer\tasks` - the file paths of the pictures you sent to NuTasks (and temporary PNG copies while the AI engine works), and how each job ended.
- **Convert logs**: `%LOCALAPPDATA%\NuViewer\logs` - only when you tick *Write a log*.
- **Card transfers (NuImporter)**: `%LOCALAPPDATA%\NuViewer\transfers` - the transfer settings, the current checklist and log (file paths), and a history of finished runs.
- **Quick convert queue**: `%LOCALAPPDATA%\NuViewer\convq` - lists of file paths waiting for a conversion started from Explorer.
- **Reading statistics**: `%LOCALAPPDATA%\NuViewer\decode-stats.txt` - how long each picture format took to read, written when the viewer quits.
- **Downloaded helper**: `%LOCALAPPDATA%\NuViewer\tools\zadig.exe` - only when you clicked *Install WinUSB driver* (setup and portable version).
- **Crash log**: `%LOCALAPPDATA%\NuViewer\crash.log` - written when a program hits an internal error. It can hold file paths (and a backtrace), and it is **never sent anywhere**.
- **Star ratings, colour labels and edits**: a small sidecar file next to the picture (`NAME.xmp`) and NuEditor's pair file (`NAME.EXT.nuedit`) - only when you ask for them.
- **Temporary files**: beside a file while it is saved (`.<name>.nuviewer-tmp`, `NAME.nunote-tmp` in NuNote) and while a job runs - renamed over the file or removed afterwards.

A portable copy keeps the same files in its `Data` folder; the Microsoft Store package keeps them in the package's data folder (`%LOCALAPPDATA%\Packages\<package family>`), and Windows removes them when the package is uninstalled.

## Searching in NuGallery

A search reads the folders you chose, or your fixed and removable drives when you pick *Whole computer*, only when you start it. It makes no index and no search history, and it never downloads online-only OneDrive files.

## Camera, screen and clipboard

Pictures from a camera, the screen or the clipboard are read and saved on your PC only. Nothing is uploaded.

## What can use the Internet - only when you start it

- **winget**: *Install ffmpeg…* / *Install 7-Zip…* in Settings opens Windows' package manager, which downloads the program from its maker. Only when you click it.
- **Zadig**: *Install WinUSB driver…* in NuImporter or NuQuick can download Zadig once, in the setup / portable version from the website (never in the Microsoft Store version). Only when you click it.
- **Website and support links** open in your browser.

Your browser and winget have their own privacy terms (from Microsoft and the sites you visit); NuViewer sees none of that traffic.

## How to delete everything

- **Installed**: uninstall NuViewer (Settings > Apps). The uninstaller asks what else to remove (cache and logs, saved originals, settings); anything it keeps can be deleted by removing `%APPDATA%\NuViewer` and `%LOCALAPPDATA%\NuViewer`.
- **Microsoft Store version**: uninstall the app; Windows removes its data folder too.
- **Portable**: delete the folder.
- **A cache folder on another drive**: if you moved the cache folder in Settings, uninstalling does not remove it - delete that folder yourself (`NuViewer-cache` inside the folder you chose).
- Pictures and the sidecar files next to them are yours - delete them yourself if you want them gone.

## Contact

Questions or a problem: the support link in the program (Help page, Settings) or <https://nuviewer.noobcyborg.com>. Publisher: Noobcyborg studio.

---

# นโยบายความเป็นส่วนตัว

**NuViewer** - เผยแพร่โดย **Noobcyborg studio** ปรับปรุงล่าสุด: **2026-12-20**

NuViewer เป็นโปรแกรมเดสก์ท็อปสำหรับ Windows หน้านี้อธิบายว่าโปรแกรมทำอะไรกับข้อมูลของคุณ ด้วยภาษาง่าย ๆ

## ไม่มีการเก็บข้อมูล

NuViewer ไม่เก็บ ไม่ส่ง ไม่ขาย และไม่แบ่งปันข้อมูลส่วนตัวใด ๆ ไม่มีบัญชีผู้ใช้ ไม่มีโฆษณา ไม่มีการติดตาม และไม่ใช้บริการวิเคราะห์ของบุคคลที่สาม ไม่มีรายงานข้อขัดข้อง สถิติการใช้งาน หรือการตรวจหาอัปเดตใด ๆ ออกจากเครื่องของคุณ โค้ดของโปรแกรมเองไม่มีโค้ดเครือข่าย: ไม่ได้เชื่อมไลบรารีเครือข่ายและไม่เปิดซ็อกเก็ต

## ข้อมูลที่เก็บไว้ในเครื่อง

ทั้งหมดอยู่ในเครื่องของคุณเป็นไฟล์ธรรมดา:

- **การตั้งค่า**: `%APPDATA%\NuViewer\settings.ini`
- **สถานะของโปรแกรมเอง**: `%APPDATA%\NuViewer` - `gallery.ini` (NuGallery: โฟลเดอร์ที่แสดงล่าสุด ซึ่งเป็นที่อยู่ไฟล์ และมุมมอง: การเรียง คอลัมน์ และขอบเขตการค้นหา แต่ไม่เก็บคำที่คุณค้น), `window.ini`, `window-nuimporter.ini` และ `<program>.window.ini` (ตำแหน่งและขนาดหน้าต่าง) รวมถึง `%LOCALAPPDATA%\NuViewer\nuquick-pos.txt` (ตำแหน่งหน้าต่างของ NuQuick)
- **พรีเซ็ต ภาษา และปลั๊กอิน**: `%APPDATA%\NuViewer\presets` (พรีเซ็ตของ NuEditor), `lang` (ไฟล์ภาษาที่คุณเพิ่มเอง), `plugins` (โฟลเดอร์ปลั๊กอิน: โปรแกรมที่คุณวางไว้เอง), `live2d` (ไฟล์ DLL ของ Live2D ที่คุณคัดลอกมา)
- **รูปขนาดย่อและแคชอื่น ๆ** (หน้าเว็บที่วาด, ไฟล์บีบอัดที่แตกแล้ว, พร็อกซีวิดีโอ, โมเดล 3 มิติที่แปลงแล้ว, MIDI ที่วาด): `%LOCALAPPDATA%\NuViewer` - ตั้งค่าให้ย้ายโฟลเดอร์แคชไปไดรฟ์อื่นได้
- **ต้นฉบับที่สำรองไว้ (undo)**: `%LOCALAPPDATA%\NuViewer\undo` - สำเนาภาพก่อนถูกเขียนทับ (หมุนภาพ, เบิร์นงานแก้ไข, quick edit) และบันทึกที่ระบุรายการเหล่านั้น (ที่อยู่ไฟล์) เป็นสำเนาภาพ ลบทิ้งเมื่อเกินหนึ่งสัปดาห์
- **คอลเลกชัน**: `%LOCALAPPDATA%\NuViewer\collections` - รายการที่อยู่ไฟล์ล้วน ๆ
- **งานเบื้องหลัง**: `%LOCALAPPDATA%\NuViewer\tasks` - ที่อยู่ไฟล์ของภาพที่คุณส่งให้ NuTasks (และสำเนา PNG ชั่วคราวระหว่างที่เอนจิน AI ทำงาน) และผลของแต่ละงาน
- **บันทึกการแปลงไฟล์**: `%LOCALAPPDATA%\NuViewer\logs` - เฉพาะเมื่อคุณติ๊ก *Write a log*
- **การโอนไฟล์จากอุปกรณ์ (NuImporter)**: `%LOCALAPPDATA%\NuViewer\transfers` - การตั้งค่าการโอน, รายการตรวจและบันทึกของรอบปัจจุบัน (ที่อยู่ไฟล์) และประวัติของรอบที่เสร็จแล้ว
- **คิวแปลงไฟล์เร็ว**: `%LOCALAPPDATA%\NuViewer\convq` - รายการที่อยู่ไฟล์ที่รอการแปลงซึ่งสั่งจาก Explorer
- **สถิติการอ่านไฟล์**: `%LOCALAPPDATA%\NuViewer\decode-stats.txt` - เวลาที่ใช้อ่านภาพแต่ละชนิด เขียนเมื่อปิดโปรแกรมดูภาพ
- **เครื่องมือที่ดาวน์โหลดมา**: `%LOCALAPPDATA%\NuViewer\tools\zadig.exe` - เฉพาะเมื่อคุณกด *Install WinUSB driver* (รุ่น setup และ portable)
- **บันทึกข้อขัดข้อง**: `%LOCALAPPDATA%\NuViewer\crash.log` - เขียนเมื่อโปรแกรมเจอข้อผิดพลาดภายใน อาจมีที่อยู่ไฟล์ (และ backtrace) และ**ไม่เคยถูกส่งไปที่ไหน**
- **ดาว ป้ายสี และงานแก้ไข**: ไฟล์เล็ก ๆ ข้างภาพ (`NAME.xmp`) และไฟล์คู่ของ NuEditor (`NAME.EXT.nuedit`) - เฉพาะเมื่อคุณสั่ง
- **ไฟล์ชั่วคราว**: ข้างไฟล์ระหว่างบันทึก (`.<name>.nuviewer-tmp`, `NAME.nunote-tmp` ใน NuNote) และระหว่างที่งานหนึ่งทำงาน - ถูกเปลี่ยนชื่อทับไฟล์หรือลบภายหลัง

รุ่นพกพาเก็บไฟล์แบบเดียวกันในโฟลเดอร์ `Data` ของมัน รุ่นจาก Microsoft Store เก็บในโฟลเดอร์ข้อมูลของแพ็กเกจ (`%LOCALAPPDATA%\Packages\<package family>`) และ Windows จะลบให้เมื่อถอนการติดตั้งแพ็กเกจ

## การค้นหาใน NuGallery

การค้นหาจะอ่านโฟลเดอร์ที่คุณเลือก หรือไดรฟ์ในเครื่องและไดรฟ์แบบถอดได้เมื่อคุณเลือก *ทั้งเครื่อง* เฉพาะเมื่อคุณสั่งค้น ไม่สร้างดัชนี ไม่เก็บประวัติการค้นหา และไม่ดาวน์โหลดไฟล์ OneDrive ที่อยู่ออนไลน์เท่านั้น

## กล้อง จอภาพ และคลิปบอร์ด

ภาพจากกล้อง จอภาพ หรือคลิปบอร์ดถูกอ่านและบันทึกในเครื่องของคุณเท่านั้น ไม่มีอะไรถูกอัปโหลด

## อะไรใช้อินเทอร์เน็ตได้ - เฉพาะเมื่อคุณสั่ง

- **winget**: ปุ่ม *Install ffmpeg…* / *Install 7-Zip…* ใน Settings เปิดตัวจัดการแพ็กเกจของ Windows ซึ่งดาวน์โหลดโปรแกรมจากผู้สร้าง เฉพาะเมื่อคุณกด
- **Zadig**: ปุ่ม *Install WinUSB driver…* ใน NuImporter หรือ NuQuick อาจดาวน์โหลด Zadig หนึ่งครั้ง เฉพาะรุ่น setup / portable จากเว็บไซต์ (ไม่ใช่รุ่น Microsoft Store) เฉพาะเมื่อคุณกด
- **ลิงก์เว็บไซต์และฝ่ายสนับสนุน** เปิดในเบราว์เซอร์ของคุณ

เบราว์เซอร์และ winget มีนโยบายความเป็นส่วนตัวของตัวเอง (จาก Microsoft และเว็บที่คุณเข้าชม) NuViewer ไม่เห็นการรับส่งเหล่านั้น

## วิธีลบข้อมูลทั้งหมด

- **รุ่นติดตั้ง**: ถอนการติดตั้ง NuViewer (Settings > Apps) ตัวถอนการติดตั้งจะถามว่าจะลบอะไรอีก (แคชและบันทึก, ต้นฉบับที่สำรองไว้, การตั้งค่า) สิ่งที่มันเก็บไว้ลบได้โดยลบ `%APPDATA%\NuViewer` และ `%LOCALAPPDATA%\NuViewer`
- **รุ่น Microsoft Store**: ถอนการติดตั้งแอป Windows จะลบโฟลเดอร์ข้อมูลของมันด้วย
- **รุ่นพกพา**: ลบโฟลเดอร์ทิ้ง
- **โฟลเดอร์แคชที่ย้ายไปไดรฟ์อื่น**: ถ้าคุณย้ายโฟลเดอร์แคชใน Settings การถอนการติดตั้งจะไม่ลบให้ - ลบโฟลเดอร์นั้นเอง (`NuViewer-cache` ในโฟลเดอร์ที่คุณเลือก)
- ภาพและไฟล์ประกอบข้างภาพเป็นของคุณ - ลบเองได้ถ้าต้องการ

## ติดต่อ

คำถามหรือปัญหา: ลิงก์สนับสนุนในโปรแกรม (หน้าช่วยเหลือ, Settings) หรือ <https://nuviewer.noobcyborg.com> ผู้เผยแพร่: Noobcyborg studio
