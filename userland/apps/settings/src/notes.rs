//! What there is to say about each setting: one line below its title, the names it is stored
//! under, and Thai words to find it by. A setting without a note works as well: it has only its
//! title then.

use crate::Section;

pub struct Note {
    pub section: Section,
    pub title: &'static str,
    /// Names in `settings.ini`, parted by spaces.
    pub names: &'static str,
    /// Says what it does, in a few words. Empty where the title does.
    pub help: &'static str,
    /// Everyday words in Thai. The titles are translated anyway.
    pub thai: &'static str,
}

const fn n(section: Section, title: &'static str, names: &'static str, help: &'static str, thai: &'static str) -> Note {
    Note { section, title, names, help, thai }
}

#[rustfmt::skip]
pub const NOTES: &[Note] = {
    use Section::*;
    &[
        n(Look, "Looks", "", "", "ธีม ชุดรูปแบบ แต่งเครื่อง"),
        n(Look, "Mode", "theme", "", "โหมดมืด โหมดสว่าง ธีมดำ ขาว กลางคืน"),
        n(Look, "Dark in the evening", "dark_times", "Turns dark and light again by itself.", "โหมดมืดอัตโนมัติ ตั้งเวลา กลางคืน"),
        n(Look, "Accent color", "accent", "For buttons, switches and what is chosen.", "สีหลัก สีปุ่ม สีเน้น"),
        n(Look, "Take it from the picture", "accent_follows", "The accent color fits the picture behind the desktop.", "สีตามวอลเปเปอร์ สีอัตโนมัติ"),
        n(Look, "Made of", "material", "What windows, cards and buttons seem to be made of.", "วัสดุ กระจก กระดาษ เซรามิก ผ้า"),
        n(Look, "Tint of glass", "glass_tint", "", "ความใส โปร่งใส กระจก"),
        n(Look, "Round corners", "roundness", "", "มุมโค้ง มุมมน เหลี่ยม"),
        n(Look, "Font", "font", "", "ฟอนต์ แบบอักษร ตัวหนังสือ"),
        n(Look, "Text size", "text_size", "Everything in windows grows with it.", "ขยายตัวหนังสือ ตัวใหญ่ ตัวเล็ก ฟอนต์ใหญ่ สายตา"),
        n(Look, "Stronger lines and text", "contrast", "Easier to see for tired eyes.", "ความคมชัด คอนทราสต์ มองไม่ชัด สายตา"),
        n(Look, "Animations and transparency", "effects", "Off makes everything calm, and a slow computer faster.", "แอนิเมชัน เอฟเฟกต์ โปร่งใส ลื่น ช้า"),
        n(Look, "Speed", "motion_speed", "How fast things move.", "ความเร็วแอนิเมชัน"),
        n(Look, "Bounce", "bounce", "How far things swing past their place.", "เด้ง สปริง"),
        n(Desktop, "Picture", "wallpaper", "", "วอลเปเปอร์ ภาพพื้นหลัง รูปหน้าจอ"),
        n(Desktop, "Only a color", "ground", "", "พื้นหลังสีเดียว สีพื้น"),
        n(Desktop, "Size of your picture", "picture_fit", "", "ขนาดภาพพื้นหลัง เต็มจอ"),
        n(Desktop, "Darker", "picture_dim", "Makes files and the time easier to read on it.", "ภาพพื้นหลังมืดลง หรี่ภาพ"),
        n(Desktop, "Another picture after", "slides", "", "สไลด์โชว์ เปลี่ยนวอลเปเปอร์อัตโนมัติ"),
        n(Desktop, "Time", "desk_clock", "", "นาฬิกาบนหน้าจอ เวลา"),
        n(Desktop, "Files", "desk_icons", "", "ไอคอน ไฟล์บนหน้าจอ"),
        n(Desktop, "Corners of the screen", "corners", "What happens when the pointer goes into a corner.", "มุมจอ ทางลัดเมาส์"),
        n(Bar, "Edge of the screen", "bar_top", "", "ทาสก์บาร์ แถบงาน ด้านบน ด้านล่าง"),
        n(Bar, "Size", "bar_size", "", "ทาสก์บาร์ ขนาดแถบ"),
        n(Bar, "Apps in the bar", "bar_centered", "", "ทาสก์บาร์ ไอคอนตรงกลาง ชิดซ้าย"),
        n(Bar, "Color", "bar_follows", "", "ทาสก์บาร์ สีแถบ"),
        n(Bar, "Hide it while it is not used", "bar_hides", "It comes back when the pointer touches the edge.", "ซ่อนแถบ ซ่อนทาสก์บาร์"),
        n(Bar, "Names of the apps", "bar_shows", "", "ชื่อแอปบนแถบ ทาสก์บาร์"),
        n(Bar, "Language of the keyboard", "", "", "ภาษาแป้นพิมพ์บนแถบ"),
        n(Bar, "Battery", "", "", "แบตเตอรี่บนแถบ"),
        n(Bar, "Date", "", "", "วันที่บนแถบ"),
        n(Bar, "Seconds", "", "", "วินาที นาฬิกา"),
        n(Windows, "Buttons of windows", "buttons_left", "", "ปุ่มปิดหน้าต่าง ย่อ ขยาย ซ้าย ขวา"),
        n(Windows, "Shadows", "shadows", "", "เงาหน้าต่าง"),
        n(Windows, "What is behind shines through", "window_glass", "For windows you open from now on. They take a little longer to draw.", "หน้าต่างโปร่งใส กระจก"),
        n(Windows, "Fill a half when dragged to an edge", "snap", "At the upper edge, the whole screen.", "แบ่งครึ่งจอ จัดหน้าต่าง"),
        n(Windows, "The keyboard follows the pointer", "focus_follows", "You type into the window under the pointer, without a click.", "โฟกัสตามเมาส์"),
        n(Display, "Brightness", "brightness", "", "ความสว่างหน้าจอ แสงจอ จอมืด จอสว่าง"),
        n(Display, "Warm colors", "night_light", "Easier on the eyes in the evening.", "แสงกลางคืน ถนอมสายตา แสงสีฟ้า จอเหลือง"),
        n(Display, "Warm colors are on", "night_times", "", "ตั้งเวลาแสงกลางคืน"),
        n(Display, "Resolution", "resolution", "More pixels leave more room for windows.", "ความละเอียดหน้าจอ ขนาดจอ จอที่สอง สองจอ"),
        n(Display, "Draw on the 3D graphics card", "draw_on_card", "For programs that start from now on. Faster when much moves at once.", "การ์ดจอ เร่งความเร็ว กราฟิก"),
        n(Sound, "Volume", "volume", "", "ความดัง เสียงดัง เสียงเบา ปิดเสียง"),
        n(Sound, "Music when Ochre starts", "startup_sound", "", "เพลงเปิดเครื่อง เสียงตอนเปิดเครื่อง"),
        n(Sound, "Listen", "", "", "ลองเสียง ทดสอบลำโพง"),
        n(Sound, "Sounds of the system", "sounds sound_events", "When something happens, such as a notification or an error.", "เสียงระบบ เสียงเตือน เสียงข้อผิดพลาด"),
        n(Notifications, "Do not disturb", "dnd", "They wait in the list next to the clock, without a sound.", "ห้ามรบกวน เงียบ ปิดแจ้งเตือน"),
        n(Notifications, "How long they show", "toast_time", "", "เวลาแสดงแจ้งเตือน"),
        n(Notifications, "Corner", "toast_place", "", "ตำแหน่งแจ้งเตือน มุมจอ"),
        n(Notifications, "Sound", "notify_sound", "", "เสียงแจ้งเตือน"),
        n(Network, "IPv4 address", "", "", "ไอพี ที่อยู่เครื่อง เน็ต อินเทอร์เน็ต"),
        n(Network, "Default gateway", "", "", "เราเตอร์ เกตเวย์"),
        n(Network, "DNS server", "", "", "ดีเอ็นเอส เน็ต"),
        n(Network, "Physical address (MAC)", "", "", "แมคแอดเดรส การ์ดแลน"),
        n(Time, "Time zone", "timezone", "", "เขตเวลา โซนเวลา ประเทศ เมือง"),
        n(Time, "12-hour clock", "clock_12h", "3:45 PM instead of 15:45", "นาฬิกา 12 ชั่วโมง 24 ชั่วโมง"),
        n(Time, "Years in Thai", "era_ce", "Counts only while the system speaks Thai.", "พ.ศ. ค.ศ. ปี ปฏิทิน"),
        n(Time, "Language of the system", "language", "Programs that are open change at once.", "เปลี่ยนภาษา ภาษาไทย อังกฤษ เมนูภาษาไทย"),
        n(Input, "Pointer speed", "mouse_speed", "", "ความเร็วเมาส์ เมาส์ช้า เมาส์เร็ว"),
        n(Input, "Pointer size", "cursor_size", "", "ลูกศรใหญ่ ขนาดเมาส์ เคอร์เซอร์"),
        n(Input, "Main button", "left_handed", "Right, for a mouse in the left hand.", "ถนัดซ้าย สลับปุ่มเมาส์ คลิก"),
        n(Input, "Wheel speed", "scroll_speed", "", "ความเร็วเลื่อน ลูกกลิ้ง"),
        n(Input, "The page follows the wheel", "scroll_natural", "As on a phone, where the finger moves the page.", "เลื่อนกลับทิศ ลูกกลิ้ง"),
        n(Input, "Layout", "keyboard", "", "แป้นพิมพ์ คีย์บอร์ด พิมพ์ไทย เกษมณี เปลี่ยนภาษา"),
        n(Input, "Layouts to change between", "keyboards", "", "แป้นพิมพ์ สลับภาษา สลับแป้น"),
        n(Input, "A held key repeats after", "key_delay", "", "กดค้าง คีย์บอร์ด แป้นพิมพ์"),
        n(Input, "How often in a second", "key_rate", "", "กดค้าง ซ้ำเร็ว คีย์บอร์ด"),
        n(Input, "Shortcuts", "", "Keys that work everywhere.", "ปุ่มลัด คีย์ลัด คีย์บอร์ด"),
        n(Account, "Name that is shown", "", "On the lock screen and in Apps.", "ชื่อผู้ใช้ เปลี่ยนชื่อ บัญชี"),
        n(Account, "Your picture", "", "", "รูปโปรไฟล์ รูปผู้ใช้ บัญชี"),
        n(Account, "Password", "", "It unlocks the screen and is asked for before changes to the system.", "รหัสผ่าน พาสเวิร์ด ตั้งรหัส เปลี่ยนรหัส"),
        n(Account, "Lock after", "lock_after", "When nobody has touched the mouse or the keys for so long.", "ล็อกหน้าจออัตโนมัติ ล็อกเครื่อง"),
        n(Account, "List of what was copied", "clip_history", "", "คลิปบอร์ด ประวัติ คัดลอก วาง"),
        n(Account, "Picture", "lock_look", "The picture of the desktop, behind the lock screen.", "ภาพหน้าจอล็อก เบลอ"),
        n(Account, "A message for everybody who sees it", "", "", "ข้อความหน้าจอล็อก เบอร์ติดต่อ"),
        n(Permissions, "Programs have to ask", "", "", "สิทธิ์แอป อนุญาต ความเป็นส่วนตัว ความปลอดภัย"),
        n(Programs, "Open files with", "", "", "เปิดไฟล์ด้วย แอปเริ่มต้น โปรแกรมเปิดไฟล์"),
        n(Machines, "Connect with other machines", "", "Everybody on this network can then see the name of this computer and ask to be paired.", "เชื่อมต่อเครื่องอื่น แชร์ไฟล์ ส่งไฟล์"),
        n(Machines, "Name of this machine", "", "", "ชื่อเครื่อง ชื่อคอมพิวเตอร์"),
        n(Machines, "Shared folder", "", "", "แชร์โฟลเดอร์ แบ่งปันไฟล์"),
        n(Machines, "Paired machines", "", "", "เครื่องที่จับคู่ ยกเลิกจับคู่"),
        n(Machines, "Others on this network", "", "", "ค้นหาเครื่องใกล้เคียง จับคู่"),
        n(Backup, "Back up your files", "", "", "สำรองไฟล์ สำรองข้อมูล แบ็กอัป แฟลชไดรฟ์"),
        n(Backup, "Bring files back", "", "", "กู้คืนไฟล์ นำไฟล์กลับมา กู้ข้อมูล"),
        n(Backup, "Save all settings", "", "", "สำรองการตั้งค่า แบ็กอัป ย้ายเครื่อง"),
        n(Backup, "Take settings from a file", "", "", "กู้คืนการตั้งค่า นำเข้า ย้ายเครื่อง"),
        n(Storage, "Space on the disks", "", "", "พื้นที่ดิสก์ ฮาร์ดดิสก์เต็ม ความจุ ที่เก็บข้อมูล"),
        n(Updates, "Check now", "", "", "ตรวจหาอัปเดต อัพเดท เวอร์ชันใหม่"),
        n(Updates, "Look for updates every day", "updates", "", "อัปเดตอัตโนมัติ อัพเดท ทุกวัน"),
        n(Updates, "Go back to the previous version", "", "", "ย้อนกลับ เวอร์ชันเก่า รุ่นก่อน"),
        n(About, "Processor", "", "", "ซีพียู หน่วยประมวลผล สเปกเครื่อง"),
        n(About, "Memory", "", "", "แรม หน่วยความจำ สเปกเครื่อง"),
        n(About, "Graphics", "", "", "การ์ดจอ กราฟิก สเปกเครื่อง"),
        n(About, "Disks", "", "", "ดิสก์ ฮาร์ดดิสก์ เอสเอสดี"),
        n(About, "Versions", "", "", "เวอร์ชัน รุ่นของระบบ"),
        n(About, "Uptime", "", "", "เปิดเครื่องมานาน"),
        n(About, "Processes", "", "", "โปรแกรมที่ทำงานอยู่ โปรเซส"),
        n(About, "Licences", "", "Of Ochre OS and of the parts that others made.", "สัญญาอนุญาต ใบอนุญาต ลิขสิทธิ์ โอเพนซอร์ส"),
        n(About, "Restart", "", "", "เริ่มเครื่องใหม่ รีบูต"),
        n(About, "Shut down", "", "", "ปิดเครื่อง ดับเครื่อง"),
        n(About, "Repair & recovery", "", "Checks the system and brings back what is damaged.", "ซ่อมระบบ กู้คืน เครื่องมีปัญหา"),
        n(About, "Reset Ochre OS", "", "Removes your files and settings. You are asked first.", "ล้างเครื่อง ลบทั้งหมด คืนค่าโรงงาน"),
    ]
};

/// Settings that are only on or off, so that a search can show the switch.
const SWITCHES: [&str; 14] = [
    "accent_follows",
    "contrast",
    "effects",
    "bar_hides",
    "window_glass",
    "snap",
    "focus_follows",
    "draw_on_card",
    "startup_sound",
    "sounds",
    "dnd",
    "clock_12h",
    "scroll_natural",
    "updates",
];

/// Rows that stand on a deeper page or in a part that is closed at first: their section, what
/// opens it, and whether that is a page of its own.
const INSIDE: [(Section, &str, bool, &[&str]); 10] = [
    (Section::Look, "Surfaces", true, &["Made of", "Tint of glass", "Round corners"]),
    (Section::Look, "Motion", true, &["Animations and transparency", "Speed", "Bounce"]),
    (Section::Desktop, "Corners of the screen", true, &["Corners of the screen"]),
    (Section::Display, "Advanced", false, &["Draw on the 3D graphics card"]),
    (Section::Input, "Shortcuts", true, &["Shortcuts"]),
    (Section::Input, "Held keys", false, &["A held key repeats after", "How often in a second"]),
    (Section::Network, "Details", false, &["Default gateway", "DNS server", "Physical address (MAC)"]),
    (Section::Account, "Password", false, &["Password"]),
    (Section::About, "Disks", false, &["Disks"]),
    (Section::About, "Versions", false, &["Versions"]),
];

pub fn note(section: Section, title: &str) -> Option<&'static Note> {
    NOTES.iter().find(|n| n.section == section && n.title == title)
}

/// The note of a setting by the name it is stored under.
pub fn named(name: &str) -> Option<&'static Note> {
    let name = if name.starts_with("screen_") { "resolution" } else { name };
    NOTES.iter().find(|n| n.names.split(' ').any(|own| own == name))
}

/// The name of a setting that a search can switch.
pub fn switched(section: Section, title: &str) -> Option<&'static str> {
    let first = note(section, title)?.names.split(' ').next()?;
    SWITCHES.contains(&first).then_some(first)
}

/// What has to be opened to see a row, and whether that is a page of its own.
pub fn holder(section: Section, title: &str) -> Option<(&'static str, bool)> {
    INSIDE.iter().find(|i| i.0 == section && i.3.contains(&title)).map(|i| (i.1, i.2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{backup, find};

    fn is_thai(text: &str) -> bool {
        text.chars().any(|c| ('\u{0e00}'..='\u{0e7f}').contains(&c))
    }

    #[test]
    fn every_stored_setting_has_a_note() {
        for s in Section::ALL {
            for name in backup::names(s.0) {
                let n = named(name).unwrap_or_else(|| panic!("{name} has no note"));
                assert_eq!(n.section, s.0, "{name}");
            }
        }
        assert!(named("language").is_some() && named("resolution").is_some() && named("screen_main").is_some());
        assert!(NOTES.iter().flat_map(|n| n.names.split(' ')).filter(|n| !n.is_empty()).all(|n| rt::settings::key_of(n).is_some()));
    }

    #[test]
    fn every_setting_can_be_found_in_both_languages() {
        for n in NOTES {
            assert!(is_thai(n.thai), "{}", n.title);
            let found = |words: &str| find::search(words).iter().any(|f| Section::ALL[f.0].0 == n.section && f.1 == Some(n.title));
            assert!(found(n.title), "{}", n.title);
            for word in n.thai.split(' ') {
                assert!(found(word), "{} by {word}", n.title);
            }
        }
        for (section, title, _) in find::ENTRIES {
            assert!(note(section, title).is_some(), "{title} has no Thai words");
        }
    }

    #[test]
    fn a_switch_in_a_search_is_on_or_off() {
        for name in SWITCHES {
            assert_eq!(abi::config::allowed(rt::settings::key_of(name).unwrap()), (0, 1), "{name}");
        }
        assert_eq!(switched(Section::Notifications, "Do not disturb"), Some("dnd"));
        assert_eq!(switched(Section::Sound, "Volume"), None);
    }

    #[test]
    fn what_is_inside_something_is_known() {
        for (section, _, _, titles) in INSIDE {
            assert!(titles.iter().all(|t| note(section, t).is_some()), "{titles:?}");
        }
        assert_eq!(holder(Section::Look, "Bounce"), Some(("Motion", true)));
        assert_eq!(holder(Section::Sound, "Volume"), None);
    }
}
