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
];

/// The title of a program in `/sys/apps`, by its file name.
pub fn title(name: &str, thai: bool) -> Option<&'static str> {
    TITLES.iter().find(|t| t.0 == name).map(|t| if thai { t.2 } else { t.1 })
}
