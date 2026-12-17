//! POI category normalisation.
//!
//! Packages carry free-form category strings (`coinlocker`,
//! `restroom.wheelchair`, `mothersroom`, …). Search, filters and guidance
//! work on the closed [`PoiCategory`] set; the raw string is kept on the POI.

use serde::{Deserialize, Serialize};

use super::normalize::normalize;
use crate::package::manifest::L10n;
use crate::package::poi::{Poi, PoiTable};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PoiCategory {
    Restroom,
    Locker,
    Elevator,
    Escalator,
    Stairs,
    Gate,
    Ticketing,
    Information,
    Atm,
    Bus,
    Taxi,
    FirstAid,
    Aed,
    NursingRoom,
    WaitingRoom,
    Food,
    Shop,
    Platform,
    Exit,
    /// A named room or tenant unit with no finer classification.
    Room,
    Walkway,
    Other,
}

/// Result of classifying a raw category string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Classified {
    pub category: PoiCategory,
    /// The category itself asserts wheelchair access (`restroom.wheelchair`).
    pub wheelchair: bool,
    /// Not a destination: voids, staff-only areas.
    pub hidden: bool,
}

/// Maps a raw category (any case, optional `.sub` qualifiers) to the closed set.
pub fn classify(raw: &str) -> Classified {
    let lower = raw.trim().to_ascii_lowercase();
    let mut parts = lower.split('.');
    let base = parts.next().unwrap_or("");
    let wheelchair = base == "multipurpose_toilet" || parts.any(|sub| matches!(sub, "wheelchair" | "accessible" | "multipurpose" | "barrierfree"));
    let category = match base {
        "restroom" | "restrooms" | "toilet" | "toilets" | "wc" | "toilet_man" | "toilet_woman" | "multipurpose_toilet" => PoiCategory::Restroom,
        "coinlocker" | "coin_locker" | "locker" | "lockers" | "baggagestorage" | "storage" => PoiCategory::Locker,
        "elevator" | "lift" | "mv" => PoiCategory::Elevator,
        "escalator" => PoiCategory::Escalator,
        "stairs" | "steps" | "stairway" => PoiCategory::Stairs,
        "faregate" | "fare_gate" | "gate" | "ticket_gate" | "ticketgate" => PoiCategory::Gate,
        "ticketing" | "ticket" | "tickets" | "ticketoffice" | "midori_no_madoguchi" => PoiCategory::Ticketing,
        "information" | "info" | "informationdesk" | "guestservices" => PoiCategory::Information,
        "atm" | "bank" => PoiCategory::Atm,
        "bus" | "busstop" | "bus_stop" => PoiCategory::Bus,
        "taxi" => PoiCategory::Taxi,
        "firstaid" | "first_aid" => PoiCategory::FirstAid,
        "aed" | "defibrillator" => PoiCategory::Aed,
        "mothersroom" | "nursingroom" | "nursing" | "babyroom" => PoiCategory::NursingRoom,
        "waitingroom" | "waiting_room" | "lounge" => PoiCategory::WaitingRoom,
        "food" | "restaurant" | "cafe" | "rest" | "foodservice" => PoiCategory::Food,
        "shop" | "store" | "retail" => PoiCategory::Shop,
        "platform" | "home" => PoiCategory::Platform,
        "exit" | "entrance" => PoiCategory::Exit,
        "room" => PoiCategory::Room,
        "walkway" | "footbridge" | "passage" => PoiCategory::Walkway,
        _ => PoiCategory::Other,
    };
    Classified { category, wheelchair, hidden: matches!(base, "opentobelow" | "nonpublic") }
}

impl PoiCategory {
    pub const ALL: [Self; 22] = [
        Self::Restroom,
        Self::Locker,
        Self::Elevator,
        Self::Escalator,
        Self::Stairs,
        Self::Gate,
        Self::Ticketing,
        Self::Information,
        Self::Atm,
        Self::Bus,
        Self::Taxi,
        Self::FirstAid,
        Self::Aed,
        Self::NursingRoom,
        Self::WaitingRoom,
        Self::Food,
        Self::Shop,
        Self::Platform,
        Self::Exit,
        Self::Room,
        Self::Walkway,
        Self::Other,
    ];

    /// Parses either a canonical name (`nursing_room`) or any raw alias (`mothersroom`).
    pub fn parse(text: &str) -> Option<Self> {
        let lower = text.trim().to_ascii_lowercase();
        if let Some(found) = Self::ALL.into_iter().find(|c| c.as_str() == lower) {
            return Some(found);
        }
        match classify(&lower).category {
            Self::Other => None,
            category => Some(category),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Restroom => "restroom",
            Self::Locker => "locker",
            Self::Elevator => "elevator",
            Self::Escalator => "escalator",
            Self::Stairs => "stairs",
            Self::Gate => "gate",
            Self::Ticketing => "ticketing",
            Self::Information => "information",
            Self::Atm => "atm",
            Self::Bus => "bus",
            Self::Taxi => "taxi",
            Self::FirstAid => "first_aid",
            Self::Aed => "aed",
            Self::NursingRoom => "nursing_room",
            Self::WaitingRoom => "waiting_room",
            Self::Food => "food",
            Self::Shop => "shop",
            Self::Platform => "platform",
            Self::Exit => "exit",
            Self::Room => "room",
            Self::Walkway => "walkway",
            Self::Other => "other",
        }
    }

    /// `(ja, en)` display label.
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Restroom => ("トイレ", "Restroom"),
            Self::Locker => ("コインロッカー", "Coin locker"),
            Self::Elevator => ("エレベーター", "Elevator"),
            Self::Escalator => ("エスカレーター", "Escalator"),
            Self::Stairs => ("階段", "Stairs"),
            Self::Gate => ("改札", "Ticket gate"),
            Self::Ticketing => ("きっぷうりば", "Tickets"),
            Self::Information => ("案内所", "Information"),
            Self::Atm => ("ATM", "ATM"),
            Self::Bus => ("バスのりば", "Bus stop"),
            Self::Taxi => ("タクシーのりば", "Taxi stand"),
            Self::FirstAid => ("救護室", "First aid"),
            Self::Aed => ("AED", "AED"),
            Self::NursingRoom => ("授乳室", "Nursing room"),
            Self::WaitingRoom => ("待合室", "Waiting room"),
            Self::Food => ("飲食店", "Food & drink"),
            Self::Shop => ("ショップ", "Shop"),
            Self::Platform => ("のりば", "Platform"),
            Self::Exit => ("出口", "Exit"),
            Self::Room => ("店舗・施設", "Facility"),
            Self::Walkway => ("通路", "Walkway"),
            Self::Other => ("その他", "Other"),
        }
    }

    /// Words a traveller types for this category, in all five languages.
    /// Generic vocabulary only — never an operator's product name.
    pub fn synonyms(self) -> &'static [&'static str] {
        match self {
            Self::Restroom => {
                &["トイレ", "お手洗い", "化粧室", "便所", "toilet", "restroom", "wc", "bathroom", "lavatory", "厕所", "洗手间", "卫生间", "化妆室", "화장실"]
            }
            Self::Locker => &[
                "コインロッカー",
                "ロッカー",
                "荷物預かり",
                "手荷物預かり",
                "手荷物",
                "クローク",
                "coin locker",
                "locker",
                "luggage storage",
                "cloakroom",
                "baggage storage",
                "left luggage",
                "储物柜",
                "置物柜",
                "寄物柜",
                "行李寄存",
                "行李寄放",
                "물품보관함",
                "코인라커",
                "라커",
                "수하물 보관",
                "물품 보관",
            ],
            Self::Elevator => &["エレベーター", "昇降機", "elevator", "lift", "电梯", "升降机", "엘리베이터", "승강기"],
            Self::Escalator => &["エスカレーター", "escalator", "扶梯", "电扶梯", "手扶梯", "에스컬레이터"],
            Self::Stairs => &["階段", "stairs", "staircase", "楼梯", "阶梯", "계단"],
            Self::Gate => &[
                "改札",
                "改札口",
                "乗り換え改札",
                "乗換改札",
                "連絡改札",
                "IC専用改札",
                "ticket gate",
                "fare gate",
                "transfer gate",
                "interchange gate",
                "gate",
                "检票口",
                "验票口",
                "闸机",
                "闸门",
                "换乘闸机",
                "轉乘閘門",
                "개찰구",
                "환승 개찰구",
            ],
            Self::Ticketing => &[
                "きっぷうりば",
                "切符売り場",
                "券売機",
                "窓口",
                "ICチャージ",
                "チャージ",
                "精算機",
                "のりこし精算",
                "乗り越し精算",
                "定期券うりば",
                "定期券",
                "ticket office",
                "tickets",
                "ticket machine",
                "fare adjustment",
                "ic top up",
                "top up",
                "recharge",
                "paper ticket",
                "commuter pass",
                "售票处",
                "售票机",
                "车票",
                "补票机",
                "充值",
                "매표소",
                "승차권",
                "티켓",
                "정산기",
                "충전",
            ],
            Self::Information => &[
                "案内所",
                "インフォメーション",
                "観光案内所",
                "遺失物",
                "忘れ物",
                "information",
                "info desk",
                "lost and found",
                "concierge",
                "服务台",
                "询问处",
                "咨询处",
                "问讯处",
                "失物招领",
                "안내소",
                "안내데스크",
                "분실물",
            ],
            Self::Atm => &["ATM", "銀行", "cash machine", "bank", "取款机", "提款机", "外币兑换", "은행", "현금인출기", "환전"],
            Self::Bus => &["バス", "バスのりば", "バス停", "bus", "bus stop", "公交站", "公车站", "巴士站", "버스", "버스정류장"],
            Self::Taxi => &["タクシー", "タクシーのりば", "taxi", "cab", "出租车", "计程车", "的士", "택시", "택시승강장"],
            Self::FirstAid => &["救護室", "救護", "first aid", "medical", "医务室", "急救", "诊所", "의무실", "구호실"],
            Self::Aed => &["AED", "除細動器", "defibrillator", "除颤器", "제세동기"],
            Self::NursingRoom => &[
                "授乳室",
                "ベビールーム",
                "おむつ替え",
                "おむつ交換",
                "ベビーシート",
                "ベビーチェア",
                "nursing room",
                "baby room",
                "mothers room",
                "diaper",
                "baby changing",
                "changing table",
                "哺乳室",
                "育婴室",
                "母婴室",
                "換尿布",
                "수유실",
                "유아휴게실",
                "기저귀",
            ],
            Self::WaitingRoom => &["待合室", "waiting room", "lounge", "候车室", "休息室", "대합실"],
            Self::Food => &["飲食", "レストラン", "カフェ", "食事", "restaurant", "cafe", "food", "餐厅", "餐饮", "咖啡厅", "음식점", "식당", "카페"],
            Self::Shop => &["ショップ", "売店", "shop", "store", "商店", "便利店", "상점", "매점", "편의점"],
            Self::Platform => &["ホーム", "のりば", "platform", "track", "月台", "站台", "승강장", "플랫폼"],
            Self::Exit => &["出口", "出入口", "exit", "entrance", "출구", "출입구"],
            Self::Walkway => &["通路", "連絡通路", "walkway", "passage", "通道", "통로"],
            Self::Room | Self::Other => &[],
        }
    }

    /// Staffed points a stranded traveller can be sent to (ADR-05).
    pub fn is_staff_desk(self) -> bool {
        matches!(self, Self::Ticketing | Self::Information | Self::FirstAid)
    }

    /// Places a traveller crosses fare gates to reach by nature (platforms,
    /// exits, the gates themselves, ticketing, onward transport): "Nearest"
    /// ranks them by walking time alone. Every other category is an in-zone
    /// amenity, and a same-zone one always ranks first.
    pub fn is_gate_boundary(self) -> bool {
        matches!(self, Self::Platform | Self::Exit | Self::Gate | Self::Ticketing | Self::Bus | Self::Taxi)
    }
}

/// Extra vocabulary for any POI that asserts wheelchair access.
pub const WHEELCHAIR_SYNONYMS: &[&str] =
    &["バリアフリー", "車いす", "車椅子", "accessible", "wheelchair", "barrier free", "无障碍", "轮椅", "무장애", "휠체어"];

/// Extra vocabulary for wheelchair-accessible restrooms specifically.
pub const ACCESSIBLE_RESTROOM_SYNONYMS: &[&str] = &[
    "バリアフリートイレ",
    "車いすトイレ",
    "車椅子トイレ",
    "多目的トイレ",
    "多機能トイレ",
    "だれでもトイレ",
    "accessible restroom",
    "accessible toilet",
    "无障碍厕所",
    "多功能厕所",
    "장애인화장실",
];

/// Extra vocabulary indexed only on restrooms explicitly tagged as ostomate-equipped
/// (never inferred from generic wheelchair stalls).
pub const OSTOMATE_SYNONYMS: &[&str] = &["オストメイト", "ostomate"];

/// Extra vocabulary indexed only on restrooms explicitly tagged with diaper/baby changing
/// (never inferred from generic wheelchair stalls).
pub const DIAPER_SYNONYMS: &[&str] = &["おむつ替え", "ベビーシート", "diaper"];

/// The 9 station quick-chips shown at the top of the station browse sheet, in
/// canonical display order. Shells show only chips with `count > 0` in the
/// active package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickChip {
    Restroom,
    Locker,
    TicketOffice,
    Atm,
    ReservedSeat,
    SouvenirBento,
    Convenience,
    Cafe,
    Takeout,
}

impl QuickChip {
    pub const ALL: [Self; 9] =
        [Self::Restroom, Self::Locker, Self::TicketOffice, Self::Atm, Self::ReservedSeat, Self::SouvenirBento, Self::Convenience, Self::Cafe, Self::Takeout];

    pub fn id(self) -> &'static str {
        match self {
            Self::Restroom => "restroom",
            Self::Locker => "locker",
            Self::TicketOffice => "ticket_office",
            Self::Atm => "atm",
            Self::ReservedSeat => "reserved_seat",
            Self::SouvenirBento => "souvenir_bento",
            Self::Convenience => "convenience",
            Self::Cafe => "cafe",
            Self::Takeout => "takeout",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let lower = text.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|chip| chip.id() == lower)
    }

    /// `(ja, en)` display label for the quick-chip.
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Restroom => ("トイレ", "Restrooms"),
            Self::Locker => ("コインロッカー", "Coin Lockers"),
            Self::TicketOffice => ("きっぷうりば", "Ticket Office"),
            Self::Atm => ("ATM", "ATM"),
            Self::ReservedSeat => ("指定席うりば", "Reserved Seats"),
            Self::SouvenirBento => ("お土産・弁当", "Souvenirs & Bento"),
            Self::Convenience => ("コンビニ", "Convenience"),
            Self::Cafe => ("カフェ", "Cafe"),
            Self::Takeout => ("テイクアウト", "Takeout"),
        }
    }

    /// Canonical Sta.Navi icon stem, without the asset prefix.
    pub fn icon_id(self) -> &'static str {
        match self {
            Self::Restroom => "toilet",
            Self::Locker => "locker",
            Self::TicketOffice => "ticket",
            Self::Atm => "atm",
            Self::ReservedSeat => "ticket",
            Self::SouvenirBento | Self::Convenience | Self::Cafe | Self::Takeout => "shop",
        }
    }

    /// Normalised substring needles for keyword-gated quick-chips.
    /// Every needle must already satisfy `needle == normalize(needle)`.
    pub fn needles(self) -> &'static [&'static str] {
        match self {
            Self::Restroom | Self::Locker | Self::TicketOffice | Self::Atm => &[],
            Self::ReservedSeat => &["reserved", "reservedseat", "指定席", "していせき", "지정석"],
            Self::SouvenirBento => &[
                "souvenir",
                "gift",
                "bento",
                "lunchbox",
                "土产",
                "みやげ",
                "弁当",
                "べんとう",
                "站弁",
                "えきべん",
                "铭果",
                "めいか",
                "便当",
                "伴手礼",
                "纪念品",
                "기념품",
                "도시락",
            ],
            Self::Convenience => &["convenience", "kiosk", "cvs", "こんびに", "卖店", "ばいてん", "便利店", "超商", "편의점"],
            Self::Cafe => &["cafe", "coffee", "espresso", "teahouse", "かふぇ", "こひ", "珈琲", "吃茶", "きっさ", "咖啡", "카페"],
            Self::Takeout => &[
                "takeout",
                "takeaway",
                "bakery",
                "deli",
                "sandwich",
                "onigiri",
                "ていくあうと",
                "持ち归り",
                "もちかえり",
                "ぱんや",
                "ぱん屋",
                "ぱん工房",
                "べかり",
                "おにぎり",
                "おむすび",
                "惣菜",
                "そうざい",
                "でり",
                "面包",
                "外卖",
                "테이크아웃",
                "베이커리",
            ],
        }
    }

    /// The single category this chip stands for, when it is one.
    pub fn category(self) -> Option<PoiCategory> {
        match self {
            Self::Restroom => Some(PoiCategory::Restroom),
            Self::Locker => Some(PoiCategory::Locker),
            Self::TicketOffice => Some(PoiCategory::Ticketing),
            Self::Atm => Some(PoiCategory::Atm),
            _ => None,
        }
    }

    /// This chip's bit in [`Poi::chip_mask`].
    pub const fn bit(self) -> u16 {
        1 << self as u16
    }

    /// True when `poi` belongs to this quick-chip. Used both to count chips in
    /// `search.categories` and to filter results in `search.query`, so counts
    /// and query hits always agree. Reads the load-time [`Poi::chip_mask`].
    pub fn matches(self, poi: &Poi) -> bool {
        poi.chip_mask & self.bit() != 0
    }

    /// Every chip `poi` belongs to, as a [`Poi::chip_mask`]. Runs once per
    /// POI at load: the keyword-gated chips normalise text.
    pub fn mask_of(poi: &Poi) -> u16 {
        Self::ALL.into_iter().filter(|chip| chip.classify(poi)).fold(0, |mask, chip| mask | chip.bit())
    }

    fn classify(self, poi: &Poi) -> bool {
        match self {
            Self::Restroom => poi.category == PoiCategory::Restroom,
            Self::Locker => poi.category == PoiCategory::Locker,
            Self::TicketOffice => poi.category == PoiCategory::Ticketing,
            Self::Atm => poi.category == PoiCategory::Atm,
            Self::ReservedSeat => (poi.category == PoiCategory::Ticketing || poi.category_raw.contains("reserved")) && poi_has_any(poi, self.needles()),
            Self::SouvenirBento => {
                matches!(poi.category, PoiCategory::Shop | PoiCategory::Food | PoiCategory::Room | PoiCategory::Other) && poi_has_any(poi, self.needles())
            }
            Self::Convenience => matches!(poi.category, PoiCategory::Shop | PoiCategory::Room | PoiCategory::Other) && poi_has_any(poi, self.needles()),
            Self::Cafe => {
                matches!(poi.category, PoiCategory::Food | PoiCategory::Shop | PoiCategory::Room | PoiCategory::Other) && poi_has_any(poi, self.needles())
            }
            Self::Takeout => {
                matches!(poi.category, PoiCategory::Food | PoiCategory::Shop | PoiCategory::Room | PoiCategory::Other) && poi_has_any(poi, self.needles())
            }
        }
    }
}

/// Checks whether any normalised text field of `poi` contains one of `needles`
/// (which must already be in [`normalize`]d form).
fn poi_has_any(poi: &Poi, needles: &[&str]) -> bool {
    let check = |raw: &str| {
        if raw.is_empty() {
            return false;
        }
        let norm = normalize(raw);
        needles.iter().any(|needle| norm.contains(needle))
    };
    check(&poi.category_raw)
        || poi.icon_id.as_deref().is_some_and(check)
        || check(poi.name.ja())
        || (poi.name.en() != poi.name.ja() && check(poi.name.en()))
        || poi.kind.as_ref().is_some_and(|k| check(k.ja()) || (k.en() != k.ja() && check(k.en())))
        || poi.keywords.iter().any(|k| check(k))
}

/// Maps an IMDF category, marker token or SVG path to a canonical Sta.Navi icon stem.
pub fn stanavi_icon_of_raw(raw: &str) -> Option<&'static str> {
    let lower = raw.trim().to_ascii_lowercase();
    let file = lower.rsplit('/').next()?;
    let stem = file.strip_suffix(".svg").unwrap_or(file);
    let stem = stem.strip_prefix("marker_").unwrap_or(stem);
    let token = ["poi_default_", "map_facility_", "map_floor_access_"].iter().find_map(|prefix| stem.strip_prefix(prefix)).unwrap_or(stem);
    let direct = match token {
        "info" => Some("information"),
        "male" | "toilet_man" | "restroom.male" | "toilet.male" => Some("toilet_man"),
        "female" | "toilet_woman" | "restroom.female" | "toilet.female" => Some("toilet_woman"),
        "multipurpose" | "multipurpose_toilet" | "restroom.multipurpose" | "restroom.wheelchair" | "restroom.accessible" | "restroom.barrierfree" => {
            Some("multipurpose_toilet")
        }
        "wc" => Some("toilet"),
        "midori_no_madoguchi" => Some("midori_no_madoguchi"),
        "ticket" | "ticket_office" | "reserved_seat" | "mv" | "vendingmachine.trainticket" => Some("ticket"),
        "baby" => Some("baby"),
        "smoking" => Some("smoking"),
        "coin_locker" => Some("locker"),
        "police_aed" | "kouban" => Some("police"),
        "wr" | "waiting_room" => Some("waiting_room"),
        "bt" => Some("bus"),
        "gt" | "ticket_gate" => Some("gate"),
        "hospital" | "clinic" => Some("clinic"),
        "exchange" => Some("atm"),
        "lost" => Some("lost"),
        "elevator_up" => Some("elevator_up"),
        "elevator_down" => Some("elevator_down"),
        "escalator_up" | "escalator_down" => Some("escalator"),
        "stairs_up" | "stairs_down" | "stair" => Some("stair"),
        _ => None,
    };
    if direct.is_some() {
        return direct;
    }
    let base = token.split('.').next()?;
    match base {
        "restroom" | "restrooms" | "toilet" | "toilets" => Some("toilet"),
        "information" | "informationdesk" | "concierge" | "guestservices" => Some("information"),
        "atm" | "bank" | "cashmachine" | "moneyexchange" | "changemachine" => Some("atm"),
        "coinlocker" | "lockers" | "locker" | "baggagestorage" | "storage" => Some("locker"),
        "ticketing" | "ticketmachine" | "ticketoffice" => Some("ticket"),
        "babychanging" | "nursery" | "mothersroom" | "nursingroom" | "nursing" | "babyroom" => Some("baby"),
        "smokingarea" => Some("smoking"),
        "aed" | "defibrillator" | "firstaid" | "first_aid" => Some("aed"),
        "taxi" | "taxistand" | "carrental" | "rentacar" => Some("taxi"),
        "bus" | "busstop" | "bus_stop" | "shuttle" => Some("bus"),
        "parking" | "parkingspace" | "parkandride" => Some("parking"),
        "wifi" => Some("wifi"),
        "lostandfound" => Some("lost"),
        "police" | "security" => Some("police"),
        "waitingroom" | "seating" | "lounge" => Some("waiting_room"),
        "powerchargingstation" | "charging" | "battery" => Some("battery"),
        "gate" | "ticketgate" | "faregate" | "fare_gate" => Some("gate"),
        "shop" | "store" | "retail" | "food" | "restaurant" | "cafe" | "foodservice" => Some("shop"),
        "beacon" => Some("beacon"),
        "clinic" | "hospital" | "medical" => Some("clinic"),
        "elevator" | "lift" => Some("elevator"),
        "escalator" | "movingwalkway" => Some("escalator"),
        "stairs" | "steps" | "stairway" => Some("stair"),
        "ramp" | "slope" => Some("slope"),
        _ => None,
    }
}

/// Default icon for a category. Only individual POIs distinguish restroom and ticket-office variants.
pub fn stanavi_icon_of_category(category: PoiCategory) -> &'static str {
    match category {
        PoiCategory::Restroom => "toilet",
        PoiCategory::Locker => "locker",
        PoiCategory::Elevator => "elevator",
        PoiCategory::Escalator => "escalator",
        PoiCategory::Stairs => "stair",
        PoiCategory::Gate => "gate",
        PoiCategory::Ticketing => "ticket",
        PoiCategory::Information => "information",
        PoiCategory::Atm => "atm",
        PoiCategory::Bus => "bus",
        PoiCategory::Taxi => "taxi",
        PoiCategory::FirstAid => "clinic",
        PoiCategory::Aed => "aed",
        PoiCategory::NursingRoom => "baby",
        PoiCategory::WaitingRoom => "waiting_room",
        PoiCategory::Food | PoiCategory::Shop | PoiCategory::Room => "shop",
        PoiCategory::Platform | PoiCategory::Exit | PoiCategory::Walkway | PoiCategory::Other => "other",
    }
}

/// An authored icon can specify a more precise facility than the category alone.
pub fn stanavi_icon_of_poi(poi: &Poi) -> &'static str {
    poi.icon_id
        .as_deref()
        .and_then(stanavi_icon_of_raw)
        .or_else(|| stanavi_icon_of_raw(&poi.category_raw))
        .unwrap_or_else(|| stanavi_icon_of_category(poi.category))
}

/// One chip or category entry returned by `search.categories`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CategoryChip {
    pub id: &'static str,
    pub label: L10n,
    pub icon_id: &'static str,
    pub count: u32,
}

/// Ordered quick-chips, full browseable categories, and zone availability for
/// a loaded package (`search.categories`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CategoriesSummary {
    pub chips: Vec<CategoryChip>,
    pub categories: Vec<CategoryChip>,
    pub has_zones: bool,
}

/// Additional station categories listed below the 9 quick-chips in the full
/// browseable category list (no duplicates with `QuickChip`).
const EXTRA_CATEGORIES: [PoiCategory; 13] = [
    PoiCategory::Elevator,
    PoiCategory::Gate,
    PoiCategory::Platform,
    PoiCategory::Exit,
    PoiCategory::Information,
    PoiCategory::NursingRoom,
    PoiCategory::WaitingRoom,
    PoiCategory::FirstAid,
    PoiCategory::Aed,
    PoiCategory::Bus,
    PoiCategory::Taxi,
    PoiCategory::Food,
    PoiCategory::Shop,
];

/// Computes exact visible (non-hidden) POI counts for the 9 station quick-chips
/// and the full ordered category list, plus whether the package defines fare zones.
pub fn summarize_categories(pois: &PoiTable) -> CategoriesSummary {
    let chips: Vec<CategoryChip> = QuickChip::ALL
        .into_iter()
        .map(|chip| {
            let (ja, en) = chip.label();
            let count = pois.all().iter().filter(|p| !p.hidden && chip.matches(p)).count();
            CategoryChip { id: chip.id(), label: L10n::new(ja, en), icon_id: chip.icon_id(), count: u32::try_from(count).unwrap_or(u32::MAX) }
        })
        .collect();

    let mut categories = chips.clone();
    for category in EXTRA_CATEGORIES {
        let (ja, en) = category.label();
        let count = pois.all().iter().filter(|p| !p.hidden && p.category == category).count();
        categories.push(CategoryChip {
            id: category.as_str(),
            label: L10n::new(ja, en),
            icon_id: stanavi_icon_of_category(category),
            count: u32::try_from(count).unwrap_or(u32::MAX),
        });
    }

    CategoriesSummary { chips, categories, has_zones: pois.has_zones() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_world_category_strings() {
        let cases = [
            ("coinlocker", PoiCategory::Locker),
            ("restroom", PoiCategory::Restroom),
            ("restroom.male", PoiCategory::Restroom),
            ("restroom.female", PoiCategory::Restroom),
            ("restroom.unisex", PoiCategory::Restroom),
            ("mothersroom", PoiCategory::NursingRoom),
            ("ticketing", PoiCategory::Ticketing),
            ("atm", PoiCategory::Atm),
            ("bus", PoiCategory::Bus),
            ("firstaid", PoiCategory::FirstAid),
            ("elevator", PoiCategory::Elevator),
            ("escalator", PoiCategory::Escalator),
            ("room", PoiCategory::Room),
            ("faregate", PoiCategory::Gate),
            ("information", PoiCategory::Information),
            ("aed", PoiCategory::Aed),
            ("waitingroom", PoiCategory::WaitingRoom),
            ("taxi", PoiCategory::Taxi),
            ("stairs", PoiCategory::Stairs),
            ("walkway", PoiCategory::Walkway),
            ("footbridge", PoiCategory::Walkway),
            ("unspecified", PoiCategory::Other),
            ("Coin_Locker", PoiCategory::Locker),
        ];
        for (raw, expected) in cases {
            assert_eq!(classify(raw).category, expected, "{raw}");
        }
        let wheelchair = classify("restroom.wheelchair");
        assert!(wheelchair.wheelchair && wheelchair.category == PoiCategory::Restroom);
        assert!(!classify("restroom.male").wheelchair);
        assert!(classify("opentobelow").hidden && classify("nonpublic").hidden);
        assert!(!classify("room").hidden);
    }

    #[test]
    fn parse_accepts_canonical_names_and_aliases() {
        assert_eq!(PoiCategory::parse("nursing_room"), Some(PoiCategory::NursingRoom));
        assert_eq!(PoiCategory::parse("mothersroom"), Some(PoiCategory::NursingRoom));
        assert_eq!(PoiCategory::parse("other"), Some(PoiCategory::Other));
        assert_eq!(PoiCategory::parse("no-such-thing"), None);
        for category in PoiCategory::ALL {
            assert_eq!(PoiCategory::parse(category.as_str()), Some(category));
        }
    }

    #[test]
    fn quick_chip_needles_are_all_normalized() {
        for chip in QuickChip::ALL {
            for &needle in chip.needles() {
                assert!(!needle.is_empty(), "empty needle in {:?}", chip);
                assert_eq!(needle, normalize(needle), "unnormalized needle {needle:?} in {:?}", chip);
            }
        }
    }

    #[test]
    fn quick_chip_katakana_and_false_positive_guards() {
        let make_poi = |ja: &str, en: &str| {
            let mut poi = Poi {
                id: "poi-test".to_owned(),
                name: crate::package::l10n::CompactL10n::new(ja, en),
                category: PoiCategory::Shop,
                category_raw: "shop".to_owned(),
                kind: None,
                short_name: None,
                readings: Vec::new(),
                asset_id: None,
                icon_id: None,
                keywords: Vec::new(),
                level: 0,
                xyz: [0.0; 3],
                label_point_xy: None,
                lon_lat: None,
                node: 0,
                unit_id: None,
                edge: None,
                offset_t: None,
                zone: 0,
                accessible: false,
                step_free_reachable: true,
                hidden: false,
                priority: 1.0,
                chip_mask: 0,
                frontage_xy: None,
                salience: None,
                signage_code: None,
                entrances: Vec::new(),
                name_generic: false,
                name_machine: false,
                locker_bays: None,
            };
            poi.chip_mask = QuickChip::mask_of(&poi);
            poi
        };

        let coffee_stand = make_poi("コーヒースタンド", "コーヒースタンド");
        assert!(QuickChip::Cafe.matches(&coffee_stand), "katakana-only コーヒースタンド should match Cafe");

        let tea_house = make_poi("ティーハウス", "Tea House");
        assert!(QuickChip::Cafe.matches(&tea_house), "Tea House should match Cafe");

        let bakery = make_poi("ベーカリーさくら", "ベーカリーさくら");
        assert!(QuickChip::Takeout.matches(&bakery), "katakana-only ベーカリーさくら should match Takeout");

        let japan_shop = make_poi("ジャパンショップ", "Japan Shop");
        assert!(!QuickChip::Takeout.matches(&japan_shop), "ジャパンショップ must NOT false-match Takeout");
    }

    #[test]
    fn chip_mask_is_computed_once_and_agrees_with_classification() {
        let poi = |category: PoiCategory, raw: &str, ja: &str| {
            let mut poi = Poi {
                id: "p".to_owned(),
                name: crate::package::l10n::CompactL10n::new(ja, ja),
                category,
                category_raw: raw.to_owned(),
                kind: None,
                short_name: None,
                readings: Vec::new(),
                asset_id: None,
                icon_id: None,
                keywords: Vec::new(),
                level: 0,
                xyz: [0.0; 3],
                label_point_xy: None,
                lon_lat: None,
                node: 0,
                unit_id: None,
                edge: None,
                offset_t: None,
                zone: 0,
                accessible: false,
                step_free_reachable: true,
                hidden: false,
                priority: 1.0,
                chip_mask: 0,
                frontage_xy: None,
                salience: None,
                signage_code: None,
                entrances: Vec::new(),
                name_generic: false,
                name_machine: false,
                locker_bays: None,
            };
            poi.chip_mask = QuickChip::mask_of(&poi);
            poi
        };
        let restroom = poi(PoiCategory::Restroom, "restroom", "トイレ");
        assert_eq!(restroom.chip_mask, QuickChip::Restroom.bit());
        let cafe_bakery = poi(PoiCategory::Food, "food", "カフェ ベーカリー");
        assert_eq!(cafe_bakery.chip_mask, QuickChip::Cafe.bit() | QuickChip::Takeout.bit());
        assert!(QuickChip::Cafe.matches(&cafe_bakery) && QuickChip::Takeout.matches(&cafe_bakery));
        // `matches` reads the stored mask only: clearing it un-matches.
        let cleared = Poi { chip_mask: 0, ..cafe_bakery };
        assert!(QuickChip::ALL.iter().all(|chip| !chip.matches(&cleared)));
        // Every chip has its own bit inside a u16.
        let all = QuickChip::ALL.iter().fold(0u16, |m, c| {
            assert_eq!(m & c.bit(), 0);
            m | c.bit()
        });
        assert_eq!(all.count_ones() as usize, QuickChip::ALL.len());
    }

    #[test]
    fn stanavi_icon_tokens_resolve_to_canonical_stems() {
        for stem in ["bus", "information", "locker", "midori_no_madoguchi", "multipurpose_toilet", "smoking", "ticket", "toilet_man", "toilet_woman"] {
            assert_eq!(stanavi_icon_of_raw(stem), Some(stem));
            assert_eq!(stanavi_icon_of_raw(&format!("map_facility_{stem}")), Some(stem));
            assert_eq!(stanavi_icon_of_raw(&format!("icon/map_elements/map/facility/map_facility_{stem}.svg")), Some(stem));
        }
        for (raw, stem) in [
            ("marker_toilet_man", "toilet_man"),
            ("restroom.male", "toilet_man"),
            ("restroom.female", "toilet_woman"),
            ("restroom.multipurpose", "multipurpose_toilet"),
            ("restroom.unisex", "toilet"),
            ("poi_default_atm.svg", "atm"),
            (" MAP_FLOOR_ACCESS_ELEVATOR_UP.SVG ", "elevator_up"),
            ("map_floor_access_elevator_down", "elevator_down"),
        ] {
            assert_eq!(stanavi_icon_of_raw(raw), Some(stem), "{raw}");
        }
        assert_eq!(stanavi_icon_of_raw("marker_default"), None);
        assert_eq!(stanavi_icon_of_raw("map_facility_unknown.svg"), None);
    }

    #[test]
    fn stanavi_icon_of_raw_maps_mv_to_ticket() {
        assert_eq!(stanavi_icon_of_raw("mv"), Some("ticket"));
        assert_eq!(stanavi_icon_of_raw("MV"), Some("ticket"));
    }
}
