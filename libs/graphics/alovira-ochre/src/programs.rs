//! The programs of the system.

/// File name, English title and Thai title.
const TITLES: &[(&str, &str, &str)] = &[
    ("files", "Files", "ไฟล์"),
    ("terminal", "Terminal", "เทอร์มินัล"),
    ("notepad", "Notepad", "แผ่นจดบันทึก"),
    ("browser", "Browser", "เบราว์เซอร์"),
    ("settings", "Settings", "การตั้งค่า"),
    ("paint", "Paint", "วาดภาพ"),
    ("taskmgr", "Task Manager", "ตัวจัดการงาน"),
    ("imageview", "Photos", "รูปภาพ"),
    ("wavplay", "Music", "เพลง"),
    ("shot", "Screenshot", "จับภาพหน้าจอ"),
    ("recovery", "Repair & Recovery", "ซ่อมแซมและกู้คืน"),
    ("setup", "Set up Ochre-OS", "ตั้งค่า Ochre-OS"),
    ("archives", "Archives", "ไฟล์บีบอัด"),
    ("disks", "Disks", "ดิสก์"),
    ("manual", "Help", "ช่วยเหลือ"),
    ("store", "App Store", "แอปสโตร์"),
    ("json", "JSON Viewer", "ดูข้อมูล JSON"),
    ("contacts", "Contacts", "รายชื่อติดต่อ"),
    ("calc", "Calculator", "เครื่องคิดเลข"),
    ("clock", "Clock", "นาฬิกา"),
    ("calendar", "Calendar", "ปฏิทิน"),
    ("notes", "Sticky Notes", "กระดาษโน้ต"),
    ("magnifier", "Magnifier", "แว่นขยาย"),
    ("pdfview", "PDF Viewer", "โปรแกรมดู PDF"),
    ("studio3d", "3D Studio", "สตูดิโอ 3 มิติ"),
    ("logs", "System Log", "บันทึกระบบ"),
    ("charmap", "Characters", "ตัวอักษร"),
    ("units", "Unit Converter", "แปลงหน่วย"),
    ("todo", "To-do", "สิ่งที่ต้องทำ"),
    ("focus", "Focus Timer", "จับเวลาโฟกัส"),
    ("passgen", "Password Maker", "สร้างรหัสผ่าน"),
    ("colors", "Colour Picker", "เลือกสี"),
    ("hexview", "Hex Viewer", "ดูไฟล์ฐานสิบหก"),
    ("mdview", "Markdown Reader", "อ่านมาร์กดาวน์"),
    ("usage", "Disk Usage", "การใช้พื้นที่"),
    ("compare", "Compare Files", "เทียบไฟล์"),
    ("regex", "Pattern Tester", "ทดสอบแพตเทิร์น"),
    ("convert", "Text Converter", "แปลงข้อความ"),
    ("piano", "Piano", "เปียโน"),
    ("qr", "QR Maker", "สร้างคิวอาร์โค้ด"),
    ("ledger", "Money Book", "บัญชีรายรับรายจ่าย"),
    ("vault", "Password Vault", "ตู้เก็บรหัสผ่าน"),
    ("network", "Network Tools", "เครื่องมือเครือข่าย"),
    ("weather", "Weather", "สภาพอากาศ"),
];

/// The title of a program in `/sys/apps`, by its file name.
pub fn title(name: &str, thai: bool) -> Option<&'static str> {
    TITLES.iter().find(|t| t.0 == name).map(|t| if thai { t.2 } else { t.1 })
}
