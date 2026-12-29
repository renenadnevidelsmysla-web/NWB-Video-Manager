use eframe::egui;
use std::sync::{OnceLock,atomic::{AtomicUsize,Ordering}};
use std::collections::HashMap;

pub const OPTIONS:[(&str,&str);15]=[
    ("ru","Русский"),("en","English"),("zh-Hans","中国人"),("es","Español"),("hi","हिन्दी"),
    ("pt","Português"),("ja","日本語"),("tr","Türkçe"),("uz","Ўзбекча"),("de","Deutsch"),
    ("fr","Français"),("it","Italiano"),("ru-old","Древнерусский рофлоязык"),
    ("ru-biz","Корпоративный ебланский"),("ru-1917","Дорѣформенный уважительный")
];
static ACTIVE:AtomicUsize=AtomicUsize::new(0);
pub fn index(code:&str)->usize{OPTIONS.iter().position(|o|o.0==code).unwrap_or(0)}
pub fn set(code:&str){ACTIVE.store(index(code),Ordering::Relaxed);}
pub fn current()->usize{ACTIVE.load(Ordering::Relaxed)}
fn table()->&'static HashMap<String,Vec<String>>{
    static DATA:OnceLock<HashMap<String,Vec<String>>>=OnceLock::new();
    DATA.get_or_init(||{
        let mut table:HashMap<String,Vec<String>>=serde_json::from_str(include_str!("../assets/i18n/ui.json")).expect("UI translations");
        let extra:HashMap<String,Vec<String>>=serde_json::from_str(include_str!("../assets/i18n/workspace.json")).expect("Workspace translations");
        table.extend(extra);
        table
    })
}
pub fn translate(key:&str)->&str{
    let Some(column)=current().checked_sub(2) else{return key};
    table().get(key).and_then(|row| row.get(column)).map(String::as_str).unwrap_or(key)
}
pub fn chooser(ui:&mut egui::Ui,code:&mut String){
    egui::ComboBox::from_id_salt("interface_language")
        .width(310.).height(320.)
        .selected_text(OPTIONS[index(code)].1)
        .show_ui(ui,|ui|{
            for (i,(value,label)) in OPTIONS.into_iter().enumerate(){
                if i==12{ui.separator();}
                if ui.selectable_label(code.as_str()==value,label).clicked(){*code=value.to_owned();}
            }
        });
}

pub fn fonts(ctx:&egui::Context,code:&str){
    let mut defs=egui::FontDefinitions::default();
    let mut add=|name:&str,data:&'static [u8]|{
        defs.font_data.insert(name.into(),egui::FontData::from_static(data).into());
        for family in [egui::FontFamily::Proportional,egui::FontFamily::Monospace]{
            defs.families.entry(family).or_default().push(name.into());
        }
    };
    add("extended",include_bytes!("../assets/fonts/extended.ttf"));
    add("devanagari",include_bytes!("../assets/fonts/devanagari.ttf"));
    let sc=include_bytes!("../assets/fonts/sc.otf");
    let jp=include_bytes!("../assets/fonts/jp.otf");
    if code=="ja" {add("Japanese",jp);add("Chinese",sc);}
    else {add("Chinese",sc);add("Japanese",jp);}
    ctx.set_fonts(defs);
}

#[test]
fn catalog_and_script_coverage(){
    assert_eq!(OPTIONS.len(),15);
    let faces=[include_bytes!("../assets/fonts/sc.otf").as_slice(),include_bytes!("../assets/fonts/jp.otf").as_slice(),include_bytes!("../assets/fonts/devanagari.ttf").as_slice(),include_bytes!("../assets/fonts/extended.ttf").as_slice()].map(|b|ttf_parser::Face::parse(b,0).unwrap());
    let uz = index("uz");
    assert_eq!(OPTIONS[uz].1, "Ўзбекча");
    for ch in "ЎўҚқҒғҲҳ".chars() {
        assert!(faces[3].glyph_index(ch).is_some(), "Missing Uzbek glyph {ch}");
    }
    assert!(table().len()>500);
    for (key,row) in table(){
        assert_eq!(row.len(),13,"{key}");
        assert!(!row[uz-2].contains('ʻ'), "Uzbek Latin modifier in {key}");
        for entry in row {
            assert!(!entry.trim().is_empty() && !entry.contains('⁇'),"{key}: {entry}");
            for ch in entry.chars().chain("中国人日本語हिन्दीѣіѢ".chars()){
                if matches!(ch,'\u{0900}'..='\u{097f}'|'\u{3000}'..='\u{9fff}'|'ѣ'|'Ѣ'|'і'){
                    assert!(faces.iter().any(|f| f.glyph_index(ch).is_some()),"Missing {ch} in {entry}");
                }
            }
        }
    }
}
