/// UI copy, ja and en for every key. The same words as the Android shell's
/// `i18n/Strings.kt`, which takes them from the web prototype's
/// `apps/web/src/i18n/strings.ts`; keys marked `// ios` are new to this shell.
enum Str {
    static let appName = L10n("ステナビ", "Sta.Navi")
    static let searchPlaceholder = L10n("店・設備・のりばを検索", "Search this station")
    static let back = L10n("戻る", "Back")
    static let close = L10n("閉じる", "Close")
    static let menu = L10n("メニュー", "Menu")
    static let language = L10n("言語", "Language")
    static let switchLang = L10n("Switch to English", "日本語に切り替え")
    static let here = L10n("現在地", "Current location")
    static let youAreHere = L10n("現在地", "You are here")
    static let floors = L10n("フロア切り替え", "Floor switcher")
    static let floor = L10n("フロア", "Floor") // ios: VoiceOver label of a floor button
    static let noResults = L10n("見つかりませんでした", "Nothing found")
    static let noResultsHint = L10n(
        "ひらがな・英語でも検索できます。「といれ」「locker」「かいさつ」など。",
        "Try another word — kana and English both work: \"toilet\", \"locker\", \"といれ\"."
    )
    static let goHere = L10n("ここへ行く", "Directions")
    static let startHere = L10n("ここから出発", "Start from here")
    static let stepFreeAccess = L10n("段差なしで行けます", "Step-free access")
    static let from = L10n("出発", "From")
    static let to = L10n("到着", "To")
    static let profile = L10n("経路の種類", "Route type")
    static let fastest = L10n("最速", "Fastest")
    static let shortest = L10n("最短", "Shortest")
    static let stepFree = L10n("段差なし", "Step-free")
    static let preferIndoor = L10n("屋内を優先", "Prefer indoors")
    static let swapEndpoints = L10n("出発と到着を入れ替え", "Swap start and destination")
    static let chooseStart = L10n("出発地を選択", "Choose start")
    static let chooseDestination = L10n("目的地を選択", "Choose destination")
    static let pickOnMap = L10n("地図上で選択", "Pick on map")
    static let pickStartOnMapPrompt = L10n("地図で出発地を選択", "Choose start on map")
    static let pickDestinationOnMapPrompt = L10n("地図で目的地を選択", "Choose destination on map")
    static let confirm = L10n("決定", "Confirm")
    static let pickedPoint = L10n("地図上の地点", "Picked point")
    static let selectedPoint = L10n("指定した場所", "Selected point") // a spot tapped on the floor, not a place
    static let selectedPointHint = L10n("地図上でタップした地点です。", "A spot you tapped on the map.")
    static let directionsHere = L10n("ここへ案内", "Directions here")
    static let nextFloor = L10n("次のフロアへ", "Next floor") // VoiceOver: a floor-change bubble on a route
    static let previousFloor = L10n("前のフロアへ", "Previous floor") // VoiceOver: a floor-change bubble on a route
    static let pickOffMapToast = L10n("駅構内の地点に合わせてください", "Move the pin onto the station")
    static let sameEndpointsTitle = L10n("出発地と目的地が同じです", "Start and destination are the same")
    static let sameEndpointsBody = L10n("出発地または目的地を変更してください。", "Choose a different start or destination to plan a route.")
    static let start = L10n("案内開始", "Start")
    static let stepList = L10n("経路の詳細", "Step by step")
    static let noStairs = L10n("階段・エスカレーターなし", "No stairs or escalators")
    static let noRouteTitle = L10n("段差のない経路がありません", "No step-free route")
    static let noRouteBody = L10n(
        "この経路で使えるエレベーターがすべて運転休止中です。階段を使う経路へ自動で切り替えることはありません。",
        "Every elevator on this journey is out of service. We will never switch you to stairs automatically."
    )
    static let noRouteHelp = L10n("駅係員がお手伝いします", "Station staff can help")
    static let noRouteGeneric = L10n("この条件で通れる経路が見つかりません。", "No route satisfies this profile.")
    static let noRouteFoundTitle = L10n("経路が見つかりません", "No route found")
    static let noRouteFoundBody = L10n("別の地点または施設を選んでやり直してください。", "Choose another point or place and try again.")
    static let remaining = L10n("残り", "Left")
    static let end = L10n("終了", "End")
    static let done = L10n("完了", "Done")
    static let overview = L10n("全体", "Overview")
    static let headingUp = L10n("進行方向", "Heading-up")
    static let options = L10n("オプション", "Options")
    static let navNow = L10n("すぐ", "Now")
    static let prevStep = L10n("前へ", "Back")
    static let nextStep = L10n("次へ", "Next")
    static let acceptReroute = L10n("新しい経路へ", "Use new route")
    static let keepRoute = L10n("今の経路を維持", "Keep current")
    static let fareGateChange = L10n("改札通過が変わります", "Changes fare gates")
    static let switchToFloor = L10n("に切替", "Switch to")
    static let rerouteFromFloor = L10n("から再検索", "Reroute from")
    static let takeStairsAlt = L10n("階段・エスカレーターに変更", "Take stairs / escalator")
    static let fixPosition = L10n("現在地を修正", "Fix position")
    static let confirmArrival = L10n("到着を確定", "Confirm arrival")
    static let stepFreeBlockedNav = L10n("エレベーター休止のため段差なし経路へ変更できません", "Step-free route unavailable due to outage")
    static let blockCurrentConnector = L10n("この設備を避けて迂回", "Blocked? Reroute")
    static let doorFront = L10n("前のドアが開きます", "Front doors open")
    static let doorRear = L10n("後ろのドアが開きます", "Rear doors open")
    static let doorLeft = L10n("左のドアが開きます", "Left doors open")
    static let doorRight = L10n("右のドアが開きます", "Right doors open")
    static let expandFloors = L10n("全フロアを表示", "Show all floors")
    static let routeProgress = L10n("経路の進み具合", "Route progress")
    static let arrived = L10n("到着しました", "You have arrived")
    static let arrivedShort = L10n("到着", "Arrived")
    static let demoWalkSimulator = L10n("デモ歩行シミュレーター", "Demo Walk Simulator")
    static let demoWalkHint = L10n(
        "案内中の自動歩行・速度・ルート外れやEV休止を再現します。",
        "Simulate live walking, speed, off-route rerouting, and elevator outages."
    )
    static let autoDemoWalk = L10n("案内開始時に自動歩行", "Auto-walk on start")
    static let demoWalkStartHint = L10n("案内開始後に再生・シーク・再現ツールが使えます。", "Start navigation to use playback, scrubbing, and simulation tools.")
    static let pause = L10n("一時停止", "Pause")
    static let resume = L10n("再開", "Resume")
    static let replay = L10n("もう一度", "Replay")
    static let walkSpeed = L10n("歩行速度", "Walk speed")
    static let moveStartPoint = L10n("地図で現在地を移動", "Move starting point")
    static let resetStartPoint = L10n("元の位置に戻す", "Reset")
    static let pickTeleportPrompt = L10n("マップ上の施設または通路をタップして現在地を移動", "Tap a facility or spot on the map to move your location")
    static let teleportedToast = L10n("現在地を移動しました", "Starting point moved")
    static let startPointResetToast = L10n("現在地を元の位置に戻しました", "Starting point reset")
    static let view3d = L10n("3D表示に切り替え", "Switch to 3D")
    static let view2d = L10n("2D表示に切り替え", "Switch to 2D")
    static let recenter = L10n("現在地に戻る", "Re-centre")
    static let floorLayers = L10n("フロア表示", "Floor display")
    static let singleFloor = L10n("1フロア", "Single floor")
    static let allFloors = L10n("全フロア", "All floors")
    static let explode = L10n("階層の間隔", "Floor spread")
    static func explodeLimited(_ n: Int, _ k: String) -> L10n { L10n("\(n)フロアは\(k)倍まで", "Up to \(k)× for \(n) floors") }
    static let floorsAbove = L10n("上の階", "Floors above")
    static let floorsBelow = L10n("下の階", "Floors below")
    static func floorsGap(_ a: String, _ b: String) -> L10n { L10n("\(a)〜\(b)の間の階なし", "No floors between \(a) and \(b)") }
    static let allFloorsOpen = L10n("すべての階を表示", "Show all floors")
    static let floorsGroupAbove = L10n("上層階", "Upper floors")
    static let floorsGroupGround = L10n("1階", "Ground level")
    static let floorsGroupBelow = L10n("地下", "Below ground")
    static let stackedFloors = L10n("全フロア表示中", "Shown in All floors")
    static let dataPackage = L10n("駅データ", "Station data")
    static let synthetic = L10n("合成データ（実在の駅ではありません）", "Synthetic fixture (not a real station)")
    static let loadFailed = L10n("読み込めませんでした", "Could not load package")
    static let loading = L10n("読み込み中…", "Loading…")
    static let floorCountUnit = L10n("フロア", "floors")
    static let prototypeNote = L10n("ステナビ 試作版 · 表示内容はすべてデモです", "Sta.Navi prototype · all content is demo data")
    static let bundled = L10n("同梱（合成）", "Bundled (synthetic)")
    static let onDevice = L10n("端末内", "On this device")
    static let documentsHint = L10n( // ios
        "Finder または「ファイル」アプリで .knznav をこのアプリの書類フォルダに置くと、ここに表示されます。",
        "Copy a .knznav into this app's Documents folder (Finder or the Files app) and it appears here."
    )
    static let cancel = L10n("キャンセル", "Cancel")
    static let coreInfo = L10n("コアライブラリ", "Core library")
    static let stationMap = L10n("駅構内マップ", "Station map") // ios: VoiceOver label of the map
    static let onRoute = L10n("経路が通るフロア", "on the route") // ios: VoiceOver hint of a floor the route touches
    static let selected = L10n("選択中", "selected") // ios
    static let categoriesHeader = L10n("施設をさがす", "Browse places")
    static let searchResults = L10n("検索結果", "Search results")
    static let filterThisFloor = L10n("このフロア", "This floor")
    static let filterAccessible = L10n("多目的", "Accessible")
    static let filterAll = L10n("すべて", "All")
    static let filterPaid = L10n("改札内", "Inside gates")
    static let filterFree = L10n("改札外", "Outside gates")
    static let noMatchFilters = L10n("条件に合う施設がありません", "No places match these filters")
    static let resetFilters = L10n("条件をリセット", "Reset filters")
    static let sameSideOfGates = L10n("改札を出ずに行けます", "Same side of the gates")
    static let route = L10n("経路", "Route")
    static let go = L10n("案内", "Go")

    static func walkMinutes(_ minutes: Int) -> L10n { L10n("徒歩\(minutes)分", "\(minutes) min") }
    static func showInsideGates(_ count: Int) -> L10n { L10n("改札内の\(count)件を表示", "Show \(count) inside the gates") }
    static func showOutsideGates(_ count: Int) -> L10n { L10n("改札外の\(count)件を表示", "Show \(count) outside the gates") }
    static func showOtherFloors(_ count: Int) -> L10n { L10n("ほかの階の\(count)件を表示", "Show \(count) on other floors") }

    static func resultCount(_ count: Int, _ lang: Lang) -> String {
        if lang.ui == .ja { return "\(count)件" }
        return count == 1 ? "1 place" : "\(count) places"
    }
}

/// Category names for a POI's `category`, as the web prototype's CATEGORY_LABEL words them.
func categoryLabel(_ category: String) -> L10n {
    switch category {
    case "restroom", "toilet": return L10n("トイレ", "Restrooms")
    case "locker", "coinlocker": return L10n("コインロッカー", "Coin lockers")
    case "elevator": return L10n("エレベーター", "Elevators")
    case "escalator": return L10n("エスカレーター", "Escalator")
    case "stairs": return L10n("階段", "Stairs")
    case "gate", "faregate": return L10n("改札", "Ticket gates")
    case "food", "restaurant", "cafe": return L10n("カフェ・食事", "Cafes & food")
    case "platform": return L10n("のりば", "Platforms")
    case "exit", "entrance": return L10n("出口", "Exits")
    case "shop", "retail": return L10n("ショップ", "Shops")
    case "info", "information", "ticketing": return L10n("案内・きっぷ", "Info & tickets")
    case "firstaid": return L10n("救護", "First aid")
    default: return L10n("施設", "Place")
    }
}
