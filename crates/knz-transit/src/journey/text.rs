//! Words for the traveller, in the two languages the transit documents use.
//!
//! Every host payload also carries codes (`kind`, `reason`, `state`), so a
//! host with its own string table uses those and ignores `text`.

use super::HelpReason;
use crate::car::{CarLabel, PickReason};
use crate::doc::Name;
use crate::offers::OfferStatus;

fn name(ja: String, en: String) -> Name {
    Name { ja, en: Some(en) }
}

fn en(n: &Name) -> &str {
    n.en.as_deref().unwrap_or(&n.ja)
}

fn car(label: Option<CarLabel>) -> Name {
    match label {
        // 号車 only for a real number (§10).
        Some(CarLabel::Number(n)) => name(format!("{n}号車"), format!("car {n}")),
        Some(CarLabel::FromFront { nth, .. }) => name(format!("前から{nth}両目"), format!("car {nth} from the front")),
        None => name("この列車".into(), "this train".into()),
    }
}

/// Why the recommended car changed. `outage_at` is the station whose lift is out.
pub(super) fn car_change_reason(reason: Option<PickReason>, outage_at: &Name, b: &Name) -> Name {
    match reason {
        Some(PickReason::AvoidsOutage) => name(format!("{}のエレベーターが停止中です", outage_at.ja), format!("a lift at {} is out of service", en(outage_at))),
        Some(PickReason::StepFreeLift) => name(format!("{}のエレベーターに近いドアです", b.ja), format!("its door is near the lift at {}", en(b))),
        Some(PickReason::ShortestExit) => name(format!("{}での歩く時間が短くなります", b.ja), format!("the walk at {} is shorter", en(b))),
        Some(PickReason::OnlyOption) => name("間に合うドアはここだけです".into(), "it is the only door you can reach in time".into()),
        None => name("乗る車両の情報がなくなりました".into(), "the car is no longer known".into()),
    }
}

pub(super) fn choose(any: bool, status: OfferStatus) -> Name {
    if any {
        name("乗る列車を選んでください".into(), "Choose a train".into())
    } else {
        nothing_to_offer(status)
    }
}

pub(super) fn nothing_to_offer(status: OfferStatus) -> Name {
    if status == OfferStatus::Suspended {
        return name("この路線は運転を見合わせています".into(), "Service on this line is suspended".into());
    }
    name("この時刻表に、間に合う後の列車はありません".into(), "There is no later train you can catch in this timetable".into())
}

pub(super) fn train_ended() -> Name {
    name("この列車は運転を取りやめました".into(), "This train is cancelled".into())
}

pub(super) fn next_after_ended(label: Option<CarLabel>) -> Name {
    let car = car(label);
    name(format!("この列車は運転を取りやめました。次の列車の{}にしますか？", car.ja), format!("This train is cancelled. Take the next one, {}?", en(&car)))
}

/// `closed_at`: the station where the way from the present car's door is closed.
pub(super) fn next_service(label: Option<CarLabel>, closed_at: Option<&Name>) -> Name {
    let car = car(label);
    if let Some(b) = closed_at {
        return name(
            format!("今の乗車位置からは{}で外に出られません。次の列車の{}にしますか？", b.ja, car.ja),
            format!("The way out from this door is closed at {}. Take the next train, {}?", en(b), en(&car)),
        );
    }
    name(
        format!("この列車には間に合いません。次の列車の{}にしますか？", car.ja),
        format!("You will not reach this train in time. Take the next one, {}?", en(&car)),
    )
}

/// Where live data puts the train, against what the prompt assumes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Seen {
    AsExpected,
    /// Live data puts it short of this station.
    NotYetHere,
    /// Live data says it has left this station.
    Left,
}

impl Seen {
    pub fn code(self) -> &'static str {
        match self {
            Self::AsExpected => "expected",
            Self::NotYetHere => "reported_not_here_yet",
            Self::Left => "reported_left",
        }
    }
}

pub(super) fn boarding(label: Option<CarLabel>, seen: Seen) -> Name {
    let car = car(label);
    match seen {
        Seen::AsExpected => name(format!("まもなく到着します。{}に乗りましたか？", car.ja), format!("Your train is arriving. Are you on {}?", en(&car))),
        Seen::NotYetHere => {
            name(format!("列車はまだ手前の駅のようです。{}に乗りましたか？", car.ja), format!("Your train seems to be further back. Are you on {}?", en(&car)))
        }
        Seen::Left => name("列車は発車したようです。乗りましたか？".into(), "Your train seems to have left. Are you on it?".into()),
    }
}

pub(super) fn alighting(b: &Name, seen: Seen) -> Name {
    match seen {
        Seen::AsExpected => name(format!("{}に到着します。降りましたか？", b.ja), format!("Arriving at {}. Are you off the train?", en(b))),
        Seen::NotYetHere => {
            name(format!("列車はまだ{}の手前のようです。降りましたか？", b.ja), format!("Your train seems to be short of {}. Are you off the train?", en(b)))
        }
        Seen::Left => {
            name(format!("列車は{}を発車したようです。降りましたか？", b.ja), format!("Your train seems to have left {}. Are you off the train?", en(b)))
        }
    }
}

pub(super) fn approaching(b: &Name) -> Name {
    name(format!("まもなく{}です。降りる準備をしてください", b.ja), format!("{} is next. Get ready to leave the train", en(b)))
}

pub(super) fn confirm_location() -> Name {
    name("今どこにいますか？".into(), "Where are you now?".into())
}

pub(super) fn nearest_sign(b: &Name) -> Name {
    name(format!("{}で、一番近い案内板か出口を選んでください", b.ja), format!("At {}, choose the nearest sign or exit", en(b)))
}

pub(super) fn no_indoor_map(b: &Name) -> Name {
    name(format!("{}の構内図はありません。駅の案内に従ってください", b.ja), format!("There is no indoor map of {}. Follow the signs in the station", en(b)))
}

pub(super) fn map_failed(station: &Name) -> Name {
    name(
        format!("{}の構内図を表示できません。案内は続きます", station.ja),
        format!("The indoor map of {} cannot be shown. Guidance goes on without it", en(station)),
    )
}

/// `unconfirmed`: the stations whose lifts may have stopped since the last report.
pub(super) fn lift_status(unconfirmed: &[Name]) -> Name {
    if unconfirmed.is_empty() {
        return name("エレベーターの運行状況を確認しました".into(), "Lift status is up to date".into());
    }
    let list = |names: Vec<&str>, and: &str| names.join(and);
    name(
        format!("{}のエレベーターの運行状況は未確認です", list(unconfirmed.iter().map(|n| n.ja.as_str()).collect(), "と")),
        format!("{}: lift status not confirmed", list(unconfirmed.iter().map(en).collect(), " and ")),
    )
}

pub(super) fn help(reason: HelpReason, station: &Name, riding: bool) -> Name {
    let (ja, en) = (&station.ja, en(station));
    match reason {
        HelpReason::NoStepFreeExit if riding => name(
            format!("{ja}には今、段差のない出口がありません。降りずに乗ったまま、係員に連絡してください"),
            format!("There is no step-free way out of {en} now. Stay on the train and contact staff"),
        ),
        HelpReason::NoStepFreeEntry => name(
            format!("{ja}には今、ホームまで段差のない経路がありません。駅係員に声をかけてください"),
            format!("There is no step-free way to the platform at {en} now. Ask the station staff"),
        ),
        HelpReason::NoStepFreeExit => name(
            format!("{ja}には今、段差のない出口がありません。駅係員に声をかけてください"),
            format!("There is no step-free way out of {en} now. Ask the station staff"),
        ),
        HelpReason::NoRoute => {
            name(format!("{ja}で経路が見つかりません。駅係員に声をかけてください"), format!("There is no route at {en}. Ask the station staff"))
        }
        HelpReason::WrongTrain => {
            name("次の駅で降りて、そこから経路を作り直してください".into(), "Get off at the next station and plan again from there".into())
        }
        HelpReason::GotOffEarly => name("今いる駅から経路を作り直します".into(), "Plan again from the station you are at".into()),
        HelpReason::StillOnTrain => name(
            format!("{ja}を過ぎました。次の駅で降りて、そこから経路を作り直してください"),
            format!("You are past {en}. Get off at the next station and plan again from there"),
        ),
        HelpReason::Fault => name("案内を続けられません。駅係員に声をかけてください".into(), "Guidance cannot continue. Ask the station staff".into()),
    }
}
