package dev.kanizu.nav.i18n

import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang

/**
 * UI copy, ja and en for every key. Taken verbatim from the web prototype's
 * `apps/web/src/i18n/strings.ts` wherever the key exists there, so the two
 * shells say the same thing; keys marked `// android` are new to this shell.
 */
object Str {
    val appName = L10n("ステナビ", "Sta.Navi")
    val searchPlaceholder = L10n("店・設備・のりばを検索", "Search this station")
    val back = L10n("戻る", "Back")
    val close = L10n("閉じる", "Close")
    val menu = L10n("メニュー", "Menu")
    val language = L10n("言語", "Language")
    val switchLang = L10n("Switch to English", "日本語に切り替え")
    val here = L10n("現在地", "Current location")
    val youAreHere = L10n("現在地", "You are here")
    val min = L10n("分", "min")
    val lessThanMin = L10n("1分未満", "< 1 min")
    val floors = L10n("フロア切り替え", "Floor switcher")
    val floor = L10n("フロア", "Floor") // TalkBack label of a floor button, as on iOS
    val onRoute = L10n("経路が通るフロア", "on the route") // TalkBack: a floor the route touches, as on iOS
    val noResults = L10n("見つかりませんでした", "Nothing found")
    val noResultsHint = L10n(
        "ひらがな・英語でも検索できます。「といれ」「locker」「かいさつ」など。",
        "Try another word — kana and English both work: \"toilet\", \"locker\", \"といれ\".",
    )
    val goHere = L10n("ここへ行く", "Directions")
    val startHere = L10n("ここから出発", "Start from here")
    val stepFreeAccess = L10n("段差なしで行けます", "Step-free access")
    val from = L10n("出発", "From")
    val to = L10n("到着", "To")
    val profile = L10n("経路の種類", "Route type")
    val fastest = L10n("最速", "Fastest")
    val shortest = L10n("最短", "Shortest") // android: the core's "shortest" profile
    val stepFree = L10n("段差なし", "Step-free")
    val preferIndoor = L10n("屋内を優先", "Prefer indoors")
    val swapEndpoints = L10n("出発と到着を入れ替え", "Swap start and destination")
    val chooseStart = L10n("出発地を選択", "Choose start")
    val chooseDestination = L10n("目的地を選択", "Choose destination")
    val pickOnMap = L10n("地図上で選択", "Pick on map")
    val pickStartOnMapPrompt = L10n("地図で出発地を選択", "Choose start on map")
    val pickDestinationOnMapPrompt = L10n("地図で目的地を選択", "Choose destination on map")
    val confirm = L10n("決定", "Confirm")
    val pickedPoint = L10n("地図上の地点", "Picked point")
    val selectedPoint = L10n("指定した場所", "Selected point") // a spot tapped on the floor, not a place
    val selectedPointHint = L10n("地図上でタップした地点です。", "A spot you tapped on the map.")
    val directionsHere = L10n("ここへ案内", "Directions here")
    val nextFloor = L10n("次のフロアへ", "Next floor") // TalkBack: a floor-change bubble on a route
    val previousFloor = L10n("前のフロアへ", "Previous floor") // TalkBack: a floor-change bubble on a route
    val pickOffMapToast = L10n("駅構内の地点に合わせてください", "Move the pin onto the station")
    val sameEndpointsTitle = L10n("出発地と目的地が同じです", "Start and destination are the same")
    val sameEndpointsBody = L10n("出発地または目的地を変更してください。", "Choose a different start or destination to plan a route.")
    val start = L10n("案内開始", "Start")
    val stepList = L10n("経路の詳細", "Step by step")
    val noStairs = L10n("階段・エスカレーターなし", "No stairs or escalators")
    val noRouteTitle = L10n("段差のない経路がありません", "No step-free route")
    val noRouteBody = L10n(
        "この経路で使えるエレベーターがすべて運転休止中です。階段を使う経路へ自動で切り替えることはありません。",
        "Every elevator on this journey is out of service. We will never switch you to stairs automatically.",
    )
    val noRouteHelp = L10n("駅係員がお手伝いします", "Station staff can help")
    val noRouteGeneric = L10n("この条件で通れる経路が見つかりません。", "No route satisfies this profile.")
    val noRouteFoundTitle = L10n("経路が見つかりません", "No route found")
    val noRouteFoundBody = L10n("別の地点または施設を選んでやり直してください。", "Choose another point or place and try again.")
    val remaining = L10n("残り", "Left")
    val end = L10n("終了", "End")
    val done = L10n("完了", "Done")
    val overview = L10n("全体", "Overview")
    val headingUp = L10n("進行方向", "Heading-up")
    val options = L10n("オプション", "Options")
    val navNow = L10n("すぐ", "Now")
    val prevStep = L10n("前へ", "Back")
    val nextStep = L10n("次へ", "Next")
    val acceptReroute = L10n("新しい経路へ", "Use new route")
    val keepRoute = L10n("今の経路を維持", "Keep current")
    val fareGateChange = L10n("改札通過が変わります", "Changes fare gates")
    val switchToFloor = L10n("に切替", "Switch to")
    val rerouteFromFloor = L10n("から再検索", "Reroute from")
    val takeStairsAlt = L10n("階段・エスカレーターに変更", "Take stairs / escalator")
    val fixPosition = L10n("現在地を修正", "Fix position")
    val confirmArrival = L10n("到着を確定", "Confirm arrival")
    val stepFreeBlockedNav = L10n("エレベーター休止のため段差なし経路へ変更できません", "Step-free route unavailable due to outage")
    val blockCurrentConnector = L10n("この設備を避けて迂回", "Blocked? Reroute")
    val doorFront = L10n("前のドアが開きます", "Front doors open")
    val doorRear = L10n("後ろのドアが開きます", "Rear doors open")
    val doorLeft = L10n("左のドアが開きます", "Left doors open")
    val doorRight = L10n("右のドアが開きます", "Right doors open")
    val expandFloors = L10n("全フロアを表示", "Show all floors")
    val routeProgress = L10n("経路の進み具合", "Route progress")
    val arrived = L10n("到着しました", "You have arrived")
    val arrivedShort = L10n("到着", "Arrived")
    val demoWalkSimulator = L10n("デモ歩行シミュレーター", "Demo Walk Simulator")
    val demoWalkHint = L10n(
        "案内中の自動歩行・速度・ルート外れやEV休止を再現します。",
        "Simulate live walking, speed, off-route rerouting, and elevator outages.",
    )
    val autoDemoWalk = L10n("案内開始時に自動歩行", "Auto-walk on start")
    val demoWalkStartHint = L10n("案内開始後に再生・シーク・再現ツールが使えます。", "Start navigation to use playback, scrubbing, and simulation tools.")
    val pause = L10n("一時停止", "Pause")
    val resume = L10n("再開", "Resume")
    val replay = L10n("もう一度", "Replay")
    val walkSpeed = L10n("歩行速度", "Walk speed")
    val moveStartPoint = L10n("地図で現在地を移動", "Move starting point")
    val resetStartPoint = L10n("元の位置に戻す", "Reset")
    val pickTeleportPrompt = L10n("マップ上の施設または通路をタップして現在地を移動", "Tap a facility or spot on the map to move your location")
    val teleportedToast = L10n("現在地を移動しました", "Starting point moved")
    val startPointResetToast = L10n("現在地を元の位置に戻しました", "Starting point reset")
    val view3d = L10n("3D表示に切り替え", "Switch to 3D")
    val view2d = L10n("2D表示に切り替え", "Switch to 2D")
    val recenter = L10n("現在地に戻る", "Re-centre")
    val floorLayers = L10n("フロア表示", "Floor display")
    val singleFloor = L10n("1フロア", "Single floor")
    val allFloors = L10n("全フロア", "All floors")
    val explode = L10n("階層の間隔", "Floor spread")
    fun explodeLimited(n: Int, k: String) = L10n("${n}フロアは${k}倍まで", "Up to $k× for $n floors")
    val floorsAbove = L10n("上の階", "Floors above")
    val floorsBelow = L10n("下の階", "Floors below")
    fun floorsGap(a: String, b: String) = L10n("${a}〜${b}の間の階なし", "No floors between $a and $b")
    val allFloorsOpen = L10n("すべての階を表示", "Show all floors")
    val floorsGroupAbove = L10n("上層階", "Upper floors")
    val floorsGroupGround = L10n("1階", "Ground level")
    val floorsGroupBelow = L10n("地下", "Below ground")
    val stackedFloors = L10n("全フロア表示中", "Shown in All floors")
    val dataPackage = L10n("駅データ", "Station data")
    val synthetic = L10n("合成データ（実在の駅ではありません）", "Synthetic fixture (not a real station)")
    val loadFailed = L10n("読み込めませんでした", "Could not load package")
    val switchStation = L10n("駅を切替", "Switch station")
    val loading = L10n("読み込み中…", "Loading…")
    val floorCountUnit = L10n("フロア", "floors")
    val prototypeNote = L10n("ステナビ 試作版 · 表示内容はすべてデモです", "Sta.Navi prototype · all content is demo data")
    val bundled = L10n("同梱（合成）", "Bundled (synthetic)") // android
    val onDevice = L10n("端末内", "On this device") // android
    val pushHint = L10n( // android
        "adb push で .knznav をアプリのフォルダに置くと、ここに表示されます。",
        "adb push a .knznav into the app's files folder and it appears here.",
    )
    val cancel = L10n("キャンセル", "Cancel")
    val coreInfo = L10n("コアライブラリ", "Core library") // android
    val sheetHandle = L10n("シートのつまみ", "Sheet grabber") // android: TalkBack label of the sheet's drag indicator
    val sheetNextHeight = L10n("高さを切り替え", "change the sheet's height") // android: TalkBack, what a tap on the grabber does
    val sheetExpand = L10n("シートを広げる", "Expand sheet") // android: TalkBack action
    val sheetCollapse = L10n("シートを縮める", "Collapse sheet") // android: TalkBack action
    val categoriesHeader = L10n("施設をさがす", "Browse places")
    val searchResults = L10n("検索結果", "Search results")
    val filterThisFloor = L10n("このフロア", "This floor")
    val filterAccessible = L10n("多目的", "Accessible")
    val filterAll = L10n("すべて", "All")
    val filterPaid = L10n("改札内", "Inside gates")
    val filterFree = L10n("改札外", "Outside gates")
    val noMatchFilters = L10n("条件に合う施設がありません", "No places match these filters")
    val resetFilters = L10n("条件をリセット", "Reset filters")
    val sameSideOfGates = L10n("改札を出ずに行けます", "Same side of the gates")
    val route = L10n("経路", "Route")
    val go = L10n("案内", "Go")

    fun walkMinutes(minutes: Int) = L10n("徒歩${minutes}分", "$minutes min")
    fun showInsideGates(count: Int) = L10n("改札内の${count}件を表示", "Show $count inside the gates")
    fun showOutsideGates(count: Int) = L10n("改札外の${count}件を表示", "Show $count outside the gates")
    fun showOtherFloors(count: Int) = L10n("ほかの階の${count}件を表示", "Show $count on other floors")

    fun resultCount(count: Int, lang: Lang): String =
        if (lang.ui == Lang.Ja) "${count}件" else if (count == 1) "1 place" else "$count places"
}

/** Category names for a POI's `category`, as the web prototype's CATEGORY_LABEL words them. */
fun categoryLabel(category: String): L10n = when (category) {
    "restroom", "toilet" -> L10n("トイレ", "Restrooms")
    "locker", "coinlocker" -> L10n("コインロッカー", "Coin lockers")
    "elevator" -> L10n("エレベーター", "Elevators")
    "escalator" -> L10n("エスカレーター", "Escalator")
    "stairs" -> L10n("階段", "Stairs")
    "gate", "faregate" -> L10n("改札", "Ticket gates")
    "food", "restaurant", "cafe" -> L10n("カフェ・食事", "Cafes & food")
    "platform" -> L10n("のりば", "Platforms")
    "exit", "entrance" -> L10n("出口", "Exits")
    "shop", "retail" -> L10n("ショップ", "Shops")
    "info", "information", "ticketing" -> L10n("案内・きっぷ", "Info & tickets")
    "firstaid" -> L10n("救護", "First aid")
    else -> L10n("施設", "Place")
}

/** All keys of [Str], for the completeness test. */
internal fun allStrings(): List<Pair<String, L10n>> =
    Str::class.java.declaredFields.filter { it.type == L10n::class.java }.map { f ->
        f.isAccessible = true
        f.name to f.get(Str) as L10n
    }

fun L10n.t(lang: Lang): String = get(lang)
