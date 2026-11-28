//! Old and new forms of the same kanji, so that either finds the other.

use std::sync::OnceLock;

/// Pairs of an older or variant form and the form in everyday use today.
const OLDER: &str =
    "乘乗亂乱亙亘亞亜佛仏來来俠侠俱倶倂併假仮傳伝僞偽價価儉倹兒児兔兎兩両冩写凉涼剝剥\
    剩剰劍剣劑剤勞労勳勲勵励勸勧區区卷巻卻却卽即參参吳呉單単嚙噛嚴厳囑嘱圈圏國国圍囲\
    圓円圖図團団堯尭塡填增増墮堕壓圧壘塁壞壊壤壌壯壮壹壱壺壷壽寿奧奥奬奨姬姫姸妍娛娯\
    孃嬢學学寢寝實実寫写寬寛寶宝將将專専對対尙尚屆届屛屏屬属峯峰峽峡嶋島嶌島嶽岳巖巌\
    巢巣帶帯幷并廏厩廐厩廚厨廢廃廣広廳庁强強彈弾彌弥彥彦徑径從従德徳恆恒悅悦悳徳惠恵\
    惡悪惱悩愼慎慘惨慾欲應応懷懐戀恋戰戦戲戯戶戸拂払拔抜拜拝挾挟插挿揭掲搔掻搖揺搜捜\
    摑掴擇択擊撃擔担據拠擧挙擴拡攜携攝摂攪撹收収效効敍叙敎教敕勅敘叙數数斷断旣既晉晋\
    晚晩晝昼曆暦曉暁曾曽會会查査栁柳條条棊棋棧桟榮栄槪概樂楽樓楼樞枢樣様橫横檜桧檢検\
    檮梼櫻桜權権歐欧歡歓步歩歷歴歸帰殘残殼殻毆殴每毎氣気沒没涉渉淚涙淨浄淸清淺浅渴渇\
    溪渓溫温滯滞滿満潑溌潛潜澀渋澁渋澤沢濕湿濟済濱浜濵浜瀆涜瀧滝瀨瀬灣湾熙煕燈灯燒焼\
    營営爐炉爭争爲為牀床犧犠狀状狹狭獎奨獨独獵猟獸獣獻献瑤瑶瓣弁甁瓶產産畫画當当疊畳\
    瘉癒瘦痩癡痴發発盜盗盡尽眞真硏研碎砕礙碍礦鉱祕秘祿禄禪禅禮礼稅税稱称稻稲穎頴穗穂\
    穩穏穰穣窗窓竊窃竝並簞箪粹粋絕絶絲糸經経綠緑緖緒緣縁縣県縱縦總総繡繍繩縄繪絵繼継\
    續続纖繊缺欠罐缶羣群翆翠聰聡聲声聽聴肅粛脫脱腦脳膓腸膽胆臟臓臺台與与舊旧舍舎舖舗\
    艷艶莊荘莖茎萠萌萬万蔣蒋薰薫藏蔵藝芸藥薬藪薮蘆芦處処虛虚號号螢蛍蟬蝉蟲虫蠟蝋蠶蚕\
    蠻蛮衞衛裝装襃褒覺覚覽覧觀観觸触說説謠謡證証譯訳譽誉讀読變変讓譲讚讃豐豊豫予貓猫\
    貳弐賣売賴頼贊賛踐践躰体軀躯軆体輕軽轉転辨弁辭辞辯弁遙遥遞逓遲遅邉辺邊辺郞郎鄕郷\
    醉酔醫医醬醤醱醗釀醸釋釈銳鋭錄録錢銭鍊錬鎭鎮鐵鉄鑄鋳鑛鉱閱閲關関陷陥隨随險険隱隠\
    隸隷雙双雜雑雞鶏霸覇靈霊靑青靜静頰頬顏顔顚顛顯顕飜翻飮飲餘余餠餅駈駆騷騒驅駆驒騨\
    驗験驛駅髓髄體体髙高髮髪鬪闘鬭闘鷄鶏鷗鴎鹽塩麥麦麴麹麵麺黃黄黑黒默黙點点黨党齊斉\
    齋斎齒歯齡齢龍竜龜亀𠮟叱";

/// Pairs of a compatibility character, which some older character sets keep
/// apart, and the ordinary character it stands for.
const COMPATIBLE: &str = "\u{F900}\u{8C48}\u{F901}\u{66F4}\u{F902}\u{8ECA}\u{F903}\u{8CC8}\
    \u{F904}\u{6ED1}\u{F905}\u{4E32}\u{F906}\u{53E5}\u{F907}\u{4E80}\
    \u{F908}\u{4E80}\u{F909}\u{5951}\u{F90A}\u{91D1}\u{F90B}\u{5587}\
    \u{F90C}\u{5948}\u{F90D}\u{61F6}\u{F90E}\u{7669}\u{F90F}\u{7F85}\
    \u{F910}\u{863F}\u{F911}\u{87BA}\u{F912}\u{88F8}\u{F913}\u{908F}\
    \u{F914}\u{697D}\u{F915}\u{6D1B}\u{F916}\u{70D9}\u{F917}\u{73DE}\
    \u{F918}\u{843D}\u{F919}\u{916A}\u{F91A}\u{99F1}\u{F91B}\u{4E71}\
    \u{F91C}\u{5375}\u{F91D}\u{6B04}\u{F91E}\u{721B}\u{F91F}\u{862D}\
    \u{F920}\u{9E1E}\u{F921}\u{5D50}\u{F922}\u{6FEB}\u{F923}\u{85CD}\
    \u{F924}\u{8964}\u{F925}\u{62C9}\u{F926}\u{81D8}\u{F927}\u{874B}\
    \u{F928}\u{5ECA}\u{F929}\u{6717}\u{F92A}\u{6D6A}\u{F92B}\u{72FC}\
    \u{F92C}\u{90CE}\u{F92D}\u{6765}\u{F92E}\u{51B7}\u{F92F}\u{52B4}\
    \u{F930}\u{64C4}\u{F931}\u{6AD3}\u{F932}\u{7089}\u{F933}\u{76E7}\
    \u{F934}\u{8001}\u{F935}\u{82A6}\u{F936}\u{865C}\u{F937}\u{8DEF}\
    \u{F938}\u{9732}\u{F939}\u{9B6F}\u{F93A}\u{9DFA}\u{F93B}\u{788C}\
    \u{F93C}\u{7984}\u{F93D}\u{7DD1}\u{F93E}\u{83C9}\u{F93F}\u{9332}\
    \u{F940}\u{9E7F}\u{F941}\u{8AD6}\u{F942}\u{58DF}\u{F943}\u{5F04}\
    \u{F944}\u{7C60}\u{F945}\u{807E}\u{F946}\u{7262}\u{F947}\u{78CA}\
    \u{F948}\u{8CC2}\u{F949}\u{96F7}\u{F94A}\u{5841}\u{F94B}\u{5C62}\
    \u{F94C}\u{697C}\u{F94D}\u{6D99}\u{F94E}\u{6F0F}\u{F94F}\u{7D2F}\
    \u{F950}\u{7E37}\u{F951}\u{964B}\u{F952}\u{52D2}\u{F953}\u{808B}\
    \u{F954}\u{51DC}\u{F955}\u{51CC}\u{F956}\u{7A1C}\u{F957}\u{7DBE}\
    \u{F958}\u{83F1}\u{F959}\u{9675}\u{F95A}\u{8AAD}\u{F95B}\u{62CF}\
    \u{F95C}\u{697D}\u{F95D}\u{8AFE}\u{F95E}\u{4E39}\u{F95F}\u{5BE7}\
    \u{F960}\u{6012}\u{F961}\u{7387}\u{F962}\u{7570}\u{F963}\u{5317}\
    \u{F964}\u{78FB}\u{F965}\u{4FBF}\u{F966}\u{5FA9}\u{F967}\u{4E0D}\
    \u{F968}\u{6CCC}\u{F969}\u{6570}\u{F96A}\u{7D22}\u{F96B}\u{53C2}\
    \u{F96C}\u{585E}\u{F96D}\u{7701}\u{F96E}\u{8449}\u{F96F}\u{8AAC}\
    \u{F970}\u{6BBA}\u{F971}\u{8FB0}\u{F972}\u{6C88}\u{F973}\u{62FE}\
    \u{F974}\u{82E5}\u{F975}\u{63A0}\u{F976}\u{7565}\u{F977}\u{4EAE}\
    \u{F978}\u{4E21}\u{F979}\u{6DBC}\u{F97A}\u{6881}\u{F97B}\u{7CE7}\
    \u{F97C}\u{826F}\u{F97D}\u{8AD2}\u{F97E}\u{91CF}\u{F97F}\u{52B1}\
    \u{F980}\u{5442}\u{F981}\u{5973}\u{F982}\u{5EEC}\u{F983}\u{65C5}\
    \u{F984}\u{6FFE}\u{F985}\u{792A}\u{F986}\u{95AD}\u{F987}\u{9A6A}\
    \u{F988}\u{9E97}\u{F989}\u{9ECE}\u{F98A}\u{529B}\u{F98B}\u{66A6}\
    \u{F98C}\u{6B74}\u{F98D}\u{8F62}\u{F98E}\u{5E74}\u{F98F}\u{6190}\
    \u{F990}\u{604B}\u{F991}\u{649A}\u{F992}\u{6F23}\u{F993}\u{7149}\
    \u{F994}\u{7489}\u{F995}\u{79CA}\u{F996}\u{7DF4}\u{F997}\u{806F}\
    \u{F998}\u{8F26}\u{F999}\u{84EE}\u{F99A}\u{9023}\u{F99B}\u{932C}\
    \u{F99C}\u{5217}\u{F99D}\u{52A3}\u{F99E}\u{54BD}\u{F99F}\u{70C8}\
    \u{F9A0}\u{88C2}\u{F9A1}\u{8AAC}\u{F9A2}\u{5EC9}\u{F9A3}\u{5FF5}\
    \u{F9A4}\u{637B}\u{F9A5}\u{6BAE}\u{F9A6}\u{7C3E}\u{F9A7}\u{731F}\
    \u{F9A8}\u{4EE4}\u{F9A9}\u{56F9}\u{F9AA}\u{5BE7}\u{F9AB}\u{5DBA}\
    \u{F9AC}\u{601C}\u{F9AD}\u{73B2}\u{F9AE}\u{7469}\u{F9AF}\u{7F9A}\
    \u{F9B0}\u{8046}\u{F9B1}\u{9234}\u{F9B2}\u{96F6}\u{F9B3}\u{970A}\
    \u{F9B4}\u{9818}\u{F9B5}\u{4F8B}\u{F9B6}\u{793C}\u{F9B7}\u{91B4}\
    \u{F9B8}\u{96B7}\u{F9B9}\u{60AA}\u{F9BA}\u{4E86}\u{F9BB}\u{50DA}\
    \u{F9BC}\u{5BEE}\u{F9BD}\u{5C3F}\u{F9BE}\u{6599}\u{F9BF}\u{697D}\
    \u{F9C0}\u{71CE}\u{F9C1}\u{7642}\u{F9C2}\u{84FC}\u{F9C3}\u{907C}\
    \u{F9C4}\u{7ADC}\u{F9C5}\u{6688}\u{F9C6}\u{962E}\u{F9C7}\u{5289}\
    \u{F9C8}\u{677B}\u{F9C9}\u{67F3}\u{F9CA}\u{6D41}\u{F9CB}\u{6E9C}\
    \u{F9CC}\u{7409}\u{F9CD}\u{7559}\u{F9CE}\u{786B}\u{F9CF}\u{7D10}\
    \u{F9D0}\u{985E}\u{F9D1}\u{516D}\u{F9D2}\u{622E}\u{F9D3}\u{9678}\
    \u{F9D4}\u{502B}\u{F9D5}\u{5D19}\u{F9D6}\u{6DEA}\u{F9D7}\u{8F2A}\
    \u{F9D8}\u{5F8B}\u{F9D9}\u{6144}\u{F9DA}\u{6817}\u{F9DB}\u{7387}\
    \u{F9DC}\u{9686}\u{F9DD}\u{5229}\u{F9DE}\u{540F}\u{F9DF}\u{5C65}\
    \u{F9E0}\u{6613}\u{F9E1}\u{674E}\u{F9E2}\u{68A8}\u{F9E3}\u{6CE5}\
    \u{F9E4}\u{7406}\u{F9E5}\u{75E2}\u{F9E6}\u{7F79}\u{F9E7}\u{88CF}\
    \u{F9E8}\u{88E1}\u{F9E9}\u{91CC}\u{F9EA}\u{96E2}\u{F9EB}\u{533F}\
    \u{F9EC}\u{6EBA}\u{F9ED}\u{541D}\u{F9EE}\u{71D0}\u{F9EF}\u{7498}\
    \u{F9F0}\u{85FA}\u{F9F1}\u{96A3}\u{F9F2}\u{9C57}\u{F9F3}\u{9E9F}\
    \u{F9F4}\u{6797}\u{F9F5}\u{6DCB}\u{F9F6}\u{81E8}\u{F9F7}\u{7ACB}\
    \u{F9F8}\u{7B20}\u{F9F9}\u{7C92}\u{F9FA}\u{72B6}\u{F9FB}\u{7099}\
    \u{F9FC}\u{8B58}\u{F9FD}\u{4EC0}\u{F9FE}\u{8336}\u{F9FF}\u{523A}\
    \u{FA00}\u{5207}\u{FA01}\u{5EA6}\u{FA02}\u{62D3}\u{FA03}\u{7CD6}\
    \u{FA04}\u{5B85}\u{FA05}\u{6D1E}\u{FA06}\u{66B4}\u{FA07}\u{8F3B}\
    \u{FA08}\u{884C}\u{FA09}\u{964D}\u{FA0A}\u{898B}\u{FA0B}\u{5ED3}\
    \u{FA0C}\u{5140}\u{FA0D}\u{55C0}\u{FA10}\u{585A}\u{FA11}\u{5D0E}\
    \u{FA12}\u{6674}\u{FA15}\u{51DE}\u{FA16}\u{732A}\u{FA17}\u{76CA}\
    \u{FA18}\u{793C}\u{FA19}\u{795E}\u{FA1A}\u{7965}\u{FA1B}\u{798F}\
    \u{FA1C}\u{9756}\u{FA1D}\u{7CBE}\u{FA1E}\u{7FBD}\u{FA20}\u{8612}\
    \u{FA22}\u{8AF8}\u{FA25}\u{9038}\u{FA26}\u{90FD}\u{FA2A}\u{98EF}\
    \u{FA2B}\u{98FC}\u{FA2C}\u{9928}\u{FA2D}\u{9DB4}\u{FA2E}\u{90CE}\
    \u{FA2F}\u{96B7}\u{FA30}\u{4FAE}\u{FA31}\u{50E7}\u{FA32}\u{514D}\
    \u{FA33}\u{52C9}\u{FA34}\u{52E4}\u{FA35}\u{5351}\u{FA36}\u{559D}\
    \u{FA37}\u{5606}\u{FA38}\u{5668}\u{FA39}\u{5840}\u{FA3A}\u{58A8}\
    \u{FA3B}\u{5C64}\u{FA3C}\u{5C6E}\u{FA3D}\u{6094}\u{FA3E}\u{6168}\
    \u{FA3F}\u{618E}\u{FA40}\u{61F2}\u{FA41}\u{654F}\u{FA42}\u{65E2}\
    \u{FA43}\u{6691}\u{FA44}\u{6885}\u{FA45}\u{6D77}\u{FA46}\u{6E1A}\
    \u{FA47}\u{6F22}\u{FA48}\u{716E}\u{FA49}\u{722B}\u{FA4A}\u{7422}\
    \u{FA4B}\u{7891}\u{FA4C}\u{793E}\u{FA4D}\u{7949}\u{FA4E}\u{7948}\
    \u{FA4F}\u{7950}\u{FA50}\u{7956}\u{FA51}\u{795D}\u{FA52}\u{798D}\
    \u{FA53}\u{798E}\u{FA54}\u{7A40}\u{FA55}\u{7A81}\u{FA56}\u{7BC0}\
    \u{FA57}\u{7DF4}\u{FA58}\u{7E09}\u{FA59}\u{7E41}\u{FA5A}\u{7F72}\
    \u{FA5B}\u{8005}\u{FA5C}\u{81ED}\u{FA5D}\u{8279}\u{FA5E}\u{8279}\
    \u{FA5F}\u{8457}\u{FA60}\u{8910}\u{FA61}\u{8996}\u{FA62}\u{8B01}\
    \u{FA63}\u{8B39}\u{FA64}\u{8CD3}\u{FA65}\u{8D08}\u{FA66}\u{8FB6}\
    \u{FA67}\u{9038}\u{FA68}\u{96E3}\u{FA69}\u{97FF}\u{FA6A}\u{983B}\
    \u{FA6B}\u{6075}\u{FA6C}\u{242EE}\u{FA6D}\u{8218}\u{FA70}\u{4E26}\
    \u{FA71}\u{51B5}\u{FA72}\u{5168}\u{FA73}\u{4F80}\u{FA74}\u{5145}\
    \u{FA75}\u{5180}\u{FA76}\u{52C7}\u{FA77}\u{52FA}\u{FA78}\u{559D}\
    \u{FA79}\u{5555}\u{FA7A}\u{5599}\u{FA7B}\u{55E2}\u{FA7C}\u{585A}\
    \u{FA7D}\u{58B3}\u{FA7E}\u{5944}\u{FA7F}\u{5954}\u{FA80}\u{5A62}\
    \u{FA81}\u{5B28}\u{FA82}\u{5ED2}\u{FA83}\u{5ED9}\u{FA84}\u{5F69}\
    \u{FA85}\u{5FAD}\u{FA86}\u{60D8}\u{FA87}\u{614E}\u{FA88}\u{6108}\
    \u{FA89}\u{618E}\u{FA8A}\u{6160}\u{FA8B}\u{61F2}\u{FA8C}\u{6234}\
    \u{FA8D}\u{63C4}\u{FA8E}\u{635C}\u{FA8F}\u{6452}\u{FA90}\u{6556}\
    \u{FA91}\u{6674}\u{FA92}\u{6717}\u{FA93}\u{671B}\u{FA94}\u{6756}\
    \u{FA95}\u{6B79}\u{FA96}\u{6BBA}\u{FA97}\u{6D41}\u{FA98}\u{6EDB}\
    \u{FA99}\u{6ECB}\u{FA9A}\u{6F22}\u{FA9B}\u{701E}\u{FA9C}\u{716E}\
    \u{FA9D}\u{77A7}\u{FA9E}\u{7235}\u{FA9F}\u{72AF}\u{FAA0}\u{732A}\
    \u{FAA1}\u{7471}\u{FAA2}\u{7506}\u{FAA3}\u{753B}\u{FAA4}\u{761D}\
    \u{FAA5}\u{761F}\u{FAA6}\u{76CA}\u{FAA7}\u{76DB}\u{FAA8}\u{76F4}\
    \u{FAA9}\u{774A}\u{FAAA}\u{7740}\u{FAAB}\u{78CC}\u{FAAC}\u{7AB1}\
    \u{FAAD}\u{7BC0}\u{FAAE}\u{7C7B}\u{FAAF}\u{7D5B}\u{FAB0}\u{7DF4}\
    \u{FAB1}\u{7F3E}\u{FAB2}\u{8005}\u{FAB3}\u{8352}\u{FAB4}\u{83EF}\
    \u{FAB5}\u{8779}\u{FAB6}\u{8941}\u{FAB7}\u{8986}\u{FAB8}\u{8996}\
    \u{FAB9}\u{8ABF}\u{FABA}\u{8AF8}\u{FABB}\u{8ACB}\u{FABC}\u{8B01}\
    \u{FABD}\u{8AFE}\u{FABE}\u{8AED}\u{FABF}\u{8B39}\u{FAC0}\u{5909}\
    \u{FAC1}\u{8D08}\u{FAC2}\u{8F38}\u{FAC3}\u{9045}\u{FAC4}\u{9199}\
    \u{FAC5}\u{9276}\u{FAC6}\u{967C}\u{FAC7}\u{96E3}\u{FAC8}\u{9756}\
    \u{FAC9}\u{97DB}\u{FACA}\u{97FF}\u{FACB}\u{980B}\u{FACC}\u{983B}\
    \u{FACD}\u{9B12}\u{FACE}\u{4E80}\u{FACF}\u{2284A}\u{FAD0}\u{22844}\
    \u{FAD1}\u{233D5}\u{FAD2}\u{3B9D}\u{FAD3}\u{4018}\u{FAD4}\u{4039}\
    \u{FAD5}\u{25249}\u{FAD6}\u{25CD0}\u{FAD7}\u{27ED3}\u{FAD8}\u{9F43}\
    \u{FAD9}\u{9F8E}";

fn pairs(list: &str) -> impl Iterator<Item = (char, char)> + '_ {
    let mut letters = list.chars();
    std::iter::from_fn(move || Some((letters.next()?, letters.next()?)))
}

/// The letters that the table below covers; every ideograph in common use.
const FIRST: u32 = 0x3400;
const LAST: u32 = 0xFAFF;

/// The form of a kanji that is compared in searches: today's form.
pub(crate) fn modern(c: char) -> char {
    // By letter: today's form, or zero where it is the letter itself. Every
    // letter of a headword is looked up, so this has to be quick.
    static MODERN: OnceLock<Vec<u16>> = OnceLock::new();
    let code = u32::from(c);
    if !(FIRST..=LAST).contains(&code) {
        // One everyday letter has an older form beyond the table.
        return if c == '\u{20B9F}' { '叱' } else { c };
    }
    let table = MODERN.get_or_init(|| {
        let mut table = vec![0; (LAST - FIRST + 1) as usize];
        for (old, new) in pairs(OLDER).chain(pairs(COMPATIBLE)) {
            let (old, new) = (u32::from(old), u32::from(new));
            if (FIRST..=LAST).contains(&old) && new <= 0xFFFF {
                table[(old - FIRST) as usize] = new as u16;
            }
        }
        table
    });
    match table[(code - FIRST) as usize] {
        // A few rare compatibility letters stand for ones beyond the table.
        0 if code >= 0xF900 => pairs(COMPATIBLE)
            .find(|&(old, _)| old == c)
            .map_or(c, |(_, new)| new),
        0 => c,
        new => char::from_u32(u32::from(new)).unwrap_or(c),
    }
}

/// The older and variant forms of a kanji.
pub fn older_forms(c: char) -> Vec<char> {
    pairs(OLDER)
        .filter(|&(_, new)| new == c)
        .map(|(old, _)| old)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fold, loose_fold};

    #[test]
    fn old_and_new_forms_compare_alike() {
        assert_eq!(loose_fold("貝殼"), "貝殻");
        assert_eq!(fold("學校の體"), "学校の体");
        assert_eq!(loose_fold("\u{FA19}\u{9AD9}"), "神高");
        assert_eq!(older_forms('殻'), ['殼']);
        assert!(older_forms('貝').is_empty());
    }

    #[test]
    fn the_table_is_sound() {
        let all: Vec<_> = pairs(OLDER).chain(pairs(COMPATIBLE)).collect();
        assert_eq!(
            all.len() * 2,
            OLDER.chars().count() + COMPATIBLE.chars().count()
        );
        for &(old, new) in &all {
            assert_ne!(old, new);
            // The quick look-up gives what the table says.
            assert_eq!(modern(old), new);
            // One step reaches today's form.
            assert_eq!(modern(new), new, "{old} {new}");
            assert_eq!(modern(old), new, "{old} {new}");
        }
    }
}
