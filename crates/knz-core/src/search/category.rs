//! POI category normalisation.
//!
//! Packages carry free-form category strings (`coinlocker`,
//! `restroom.wheelchair`, `mothersroom`, …). Search, filters and guidance
//! work on the closed [`PoiCategory`] set; the raw string is kept on the POI.

use serde::{Deserialize, Serialize};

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
    let wheelchair = parts.any(|sub| matches!(sub, "wheelchair" | "accessible" | "multipurpose" | "barrierfree"));
    let category = match base {
        "restroom" | "restrooms" | "toilet" | "toilets" | "wc" => PoiCategory::Restroom,
        "coinlocker" | "coin_locker" | "locker" | "lockers" | "baggagestorage" | "storage" => PoiCategory::Locker,
        "elevator" | "lift" | "mv" => PoiCategory::Elevator,
        "escalator" => PoiCategory::Escalator,
        "stairs" | "steps" | "stairway" => PoiCategory::Stairs,
        "faregate" | "fare_gate" | "gate" | "ticket_gate" | "ticketgate" => PoiCategory::Gate,
        "ticketing" | "ticket" | "tickets" | "ticketoffice" => PoiCategory::Ticketing,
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

    /// Words a traveller types for this category, in either language.
    /// Generic vocabulary only — never an operator's product name.
    pub fn synonyms(self) -> &'static [&'static str] {
        match self {
            Self::Restroom => &["トイレ", "お手洗い", "化粧室", "便所", "toilet", "restroom", "wc", "bathroom", "lavatory"],
            Self::Locker => &["コインロッカー", "ロッカー", "荷物預かり", "coin locker", "locker", "luggage storage"],
            Self::Elevator => &["エレベーター", "昇降機", "elevator", "lift"],
            Self::Escalator => &["エスカレーター", "escalator"],
            Self::Stairs => &["階段", "stairs", "staircase"],
            Self::Gate => &["改札", "改札口", "ticket gate", "fare gate", "gate"],
            Self::Ticketing => &["きっぷうりば", "切符売り場", "券売機", "窓口", "ticket office", "tickets", "ticket machine"],
            Self::Information => &["案内所", "インフォメーション", "information", "info desk"],
            Self::Atm => &["ATM", "銀行", "cash machine", "bank"],
            Self::Bus => &["バス", "バスのりば", "バス停", "bus", "bus stop"],
            Self::Taxi => &["タクシー", "タクシーのりば", "taxi", "cab"],
            Self::FirstAid => &["救護室", "救護", "first aid", "medical"],
            Self::Aed => &["AED", "除細動器", "defibrillator"],
            Self::NursingRoom => &["授乳室", "ベビールーム", "おむつ替え", "nursing room", "baby room", "mothers room"],
            Self::WaitingRoom => &["待合室", "waiting room", "lounge"],
            Self::Food => &["飲食", "レストラン", "カフェ", "食事", "restaurant", "cafe", "food"],
            Self::Shop => &["ショップ", "売店", "shop", "store"],
            Self::Platform => &["ホーム", "のりば", "platform", "track"],
            Self::Exit => &["出口", "出入口", "exit", "entrance"],
            Self::Walkway => &["通路", "連絡通路", "walkway", "passage"],
            Self::Room | Self::Other => &[],
        }
    }

    /// Staffed points a stranded traveller can be sent to (ADR-05).
    pub fn is_staff_desk(self) -> bool {
        matches!(self, Self::Ticketing | Self::Information | Self::FirstAid)
    }
}

/// Extra vocabulary for any POI that asserts wheelchair access.
pub const WHEELCHAIR_SYNONYMS: &[&str] = &["バリアフリー", "車いす", "車椅子", "accessible", "wheelchair", "barrier free"];

/// Extra vocabulary for wheelchair-accessible restrooms specifically.
pub const ACCESSIBLE_RESTROOM_SYNONYMS: &[&str] = &["多目的トイレ", "多機能トイレ", "だれでもトイレ", "accessible restroom", "accessible toilet"];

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
}
