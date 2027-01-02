// GENERATED FROM i18n/strings.json — DO NOT EDIT BY HAND
// Regenerate with: node scripts/gen-strings.mjs

package dev.kanizu.nav.i18n

import dev.kanizu.nav.BuildConfig
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang

/**
 * Five-language UI copy generated from `i18n/strings.json` (shared single source of truth
 * across Web, Android, and iOS). Every key ships in `ja`, `en`, `zh-Hant`, `zh-Hans`, and `ko`.
 */
object Str {
    val appName = L10n(ja = "ステナビ", en = "Sta.Navi", zhHant = "Sta.Navi", zhHans = "Sta.Navi", ko = "Sta.Navi")
    val journeyScheduled = L10n(ja = "時刻表", en = "Scheduled", zhHant = "依時刻表", zhHans = "按时刻表", ko = "시간표 기준")
    val journeyTimes = L10n(ja = "発車時刻（日本時間）", en = "Departures (JST)", zhHant = "發車時間（日本時間）", zhHans = "发车时间（日本时间）", ko = "출발 시각(일본 시간)")
    val journeyCheckClock = L10n(ja = "駅の時計をご確認ください。", en = "Check the station clock.", zhHant = "請核對車站的時鐘。", zhHans = "请核对车站的时钟。", ko = "역의 시계를 확인하세요.")
    val toeiCredit = L10n(ja = "列車情報：東京都交通局・公共交通オープンデータ協議会（CC BY 4.0）のデータを加工して使用しています。本アプリに関するお問い合わせに交通事業者はお答えできません。", en = "Train information: processed data from 東京都交通局・公共交通オープンデータ協議会 (Toei / ODPT), CC BY 4.0. Transport operators do not answer inquiries about this app.", zhHant = "列車資訊：本應用程式使用經處理的東京都交通局・公共交通オープンデータ協議会資料（CC BY 4.0）。交通營運單位不受理有關本應用程式的查詢。", zhHans = "列车信息：本应用使用经处理的東京都交通局・公共交通オープンデータ協議会数据（CC BY 4.0）。交通运营方不受理有关本应用的咨询。", ko = "열차 정보: 東京都交通局・公共交通オープンデータ協議会의 데이터(CC BY 4.0)를 가공하여 사용합니다. 운송 사업자는 이 앱에 관한 문의에 답변하지 않습니다.")
    val mlitRailCredit = L10n(ja = "鉄道路線：国土交通省の国土数値情報「鉄道データ」（N02-24、CC BY 4.0）を加工して使用しています。", en = "Rail lines: processed National Land Numerical Information railway data (N02-24) from Japan’s Ministry of Land, Infrastructure, Transport and Tourism (MLIT), CC BY 4.0.", zhHant = "鐵路路線：使用經處理的日本國土交通省國土數值資訊鐵路資料（N02-24，CC BY 4.0）。", zhHans = "铁路线路：使用经处理的日本国土交通省国土数值信息铁路数据（N02-24，CC BY 4.0）。", ko = "철도 노선: 일본 국토교통성의 국토 수치 정보 철도 데이터(N02-24, CC BY 4.0)를 가공하여 사용합니다.")
    val searchPlaceholder = L10n(ja = "店・設備・のりばを検索", en = "Search this station", zhHant = "搜尋商店、設施、月台", zhHans = "搜索商店、设施、站台", ko = "매장·시설·승강장 검색")
    val back = L10n(ja = "戻る", en = "Back", zhHant = "返回", zhHans = "返回", ko = "뒤로")
    val cancel = L10n(ja = "キャンセル", en = "Cancel", zhHant = "取消", zhHans = "取消", ko = "취소")
    val close = L10n(ja = "閉じる", en = "Close", zhHant = "關閉", zhHans = "关闭", ko = "닫기")
    val menu = L10n(ja = "メニュー", en = "Menu", zhHant = "選單", zhHans = "菜单", ko = "메뉴")
    val language = L10n(ja = "言語", en = "Language", zhHant = "語言", zhHans = "语言", ko = "언어")
    val switchLang = L10n(ja = "Switch to English", en = "日本語に切り替え", zhHant = "切換語言", zhHans = "切换语言", ko = "언어 전환")
    val here = L10n(ja = "現在地", en = "Current location", zhHant = "目前位置", zhHans = "当前位置", ko = "현재 위치")
    val youAreHere = L10n(ja = "現在地", en = "You are here", zhHant = "您在這裡", zhHans = "您在这里", ko = "현재 위치")
    val filterPaid = L10n(ja = "改札内", en = "Inside gates", zhHant = "閘門內", zhHans = "闸机内", ko = "개찰구 안")
    val filterFree = L10n(ja = "改札外", en = "Outside gates", zhHant = "閘門外", zhHans = "闸机外", ko = "개찰구 밖")
    val min = L10n(ja = "分", en = "min", zhHant = "分鐘", zhHans = "分钟", ko = "분")
    val lessThanMin = L10n(ja = "1分未満", en = "< 1 min", zhHant = "未滿 1 分鐘", zhHans = "不足 1 分钟", ko = "1분 미만")
    val floor = L10n(ja = "フロア", en = "Floor", zhHant = "樓層", zhHans = "楼层", ko = "층")
    val floors = L10n(ja = "フロア切り替え", en = "Floor switcher", zhHant = "切換樓層", zhHans = "切换楼层", ko = "층 전환")
    val allFloors = L10n(ja = "全フロア", en = "All floors", zhHant = "所有樓層", zhHans = "全部楼层", ko = "전체 층")
    val noResults = L10n(ja = "見つかりませんでした", en = "Nothing found", zhHant = "找不到相關結果", zhHans = "未找到相关结果", ko = "검색 결과가 없습니다")
    val noResultsHint = L10n(ja = "ひらがな・英語でも検索できます。「といれ」「locker」「かいさつ」など。", en = "Try another word — kana and English both work: \"toilet\", \"locker\", \"といれ\".", zhHant = "試試其他關鍵字，支援中文、英文與日文假名，例如「廁所」、「電梯」、「toilet」。", zhHans = "试试其他关键词，支持中文、英文和日文假名，例如“洗手间”、“电梯”、“toilet”。", ko = "다른 검색어를 입력해 보세요. 한국어, 영어, 일본어 모두 지원합니다 (예: 화장실, 엘리베이터, toilet).")
    val noMatchFilters = L10n(ja = "条件に合う施設がありません", en = "No places match these filters", zhHant = "沒有符合篩選條件的設施", zhHans = "没有符合筛选条件的设施", ko = "조건에 맞는 시설이 없습니다")
    val resetFilters = L10n(ja = "条件をリセット", en = "Reset filters", zhHant = "重設篩選條件", zhHans = "重置筛选条件", ko = "필터 초기화")
    val sameSideOfGates = L10n(ja = "改札を出ずに行けます", en = "Same side of the gates", zhHant = "免出驗票閘門即可抵達", zhHans = "无需经过检票闸机", ko = "개찰구를 통과하지 않고 이동 가능")
    val filterAccessible = L10n(ja = "バリアフリー", en = "Accessible", zhHant = "無障礙", zhHans = "无障碍", ko = "배리어프리")
    val pickOnMap = L10n(ja = "地図上で選択", en = "Pick on map", zhHant = "在地圖上選擇", zhHans = "在地图上选择", ko = "지도에서 선택")
    val undo = L10n(ja = "元に戻す", en = "Undo", zhHant = "復原", zhHans = "撤销", ko = "실행 취소")
    val done = L10n(ja = "完了", en = "Done", zhHant = "完成", zhHans = "完成", ko = "완료")
    val outsideStationNote = L10n(ja = "駅構外エリア・周辺案内", en = "Outside station area", zhHant = "車站站外區域與周邊導覽", zhHans = "车站站外区域与周边导览", ko = "역 외부 구역·주변 안내")
    val route = L10n(ja = "経路", en = "Route", zhHant = "路線", zhHans = "路线", ko = "경로")
    val go = L10n(ja = "案内", en = "Go", zhHant = "前往", zhHans = "前往", ko = "안내")
    val goHere = L10n(ja = "ここへ行く", en = "Directions", zhHant = "路線導引", zhHans = "路线导航", ko = "길찾기")
    val startHere = L10n(ja = "ここから出発", en = "Start from here", zhHant = "從這裡出發", zhHans = "从这里出发", ko = "여기서 출발")
    val stepFreeAccess = L10n(ja = "段差なしで行けます", en = "Step-free access", zhHant = "可無階梯抵達", zhHans = "可无台阶到达", ko = "계단 없이 이동 가능")
    val from = L10n(ja = "出発", en = "From", zhHant = "出發", zhHans = "出发", ko = "출발")
    val to = L10n(ja = "到着", en = "To", zhHant = "抵達", zhHans = "到达", ko = "도착")
    val swapEndpoints = L10n(ja = "出発と到着を入れ替え", en = "Swap start and destination", zhHant = "交換出發與抵達", zhHans = "交换出发与到达", ko = "출발지와 도착지 바꾸기")
    val chooseDestination = L10n(ja = "目的地を選択", en = "Choose destination", zhHant = "選擇目的地", zhHans = "选择目的地", ko = "목적지 선택")
    val chooseStart = L10n(ja = "出発地を選択", en = "Choose start", zhHant = "選擇出發地", zhHans = "选择出发地", ko = "출발지 선택")
    val originPrompt = L10n(ja = "現在地を取得できません。出発地を選んでください。", en = "Your location is unavailable. Choose where you start.", zhHant = "無法取得目前位置，請選擇出發地。", zhHans = "无法获取当前位置，请选择出发地。", ko = "현재 위치를 가져올 수 없습니다. 출발지를 선택해 주세요.")
    val destinationPrompt = L10n(ja = "現在地を取得できません。目的地を選んでください。", en = "Your location is unavailable. Choose where you are going.", zhHant = "無法取得目前位置，請選擇目的地。", zhHans = "无法获取当前位置，请选择目的地。", ko = "현재 위치를 가져올 수 없습니다. 목적지를 선택해 주세요.")
    val routeStaleOverlay = L10n(ja = "EV運転状況：未確認", en = "Elevator status unconfirmed", zhHant = "電梯運作狀態：未確認", zhHans = "电梯运行状态：未确认", ko = "엘리베이터 운행 상태: 미확인")
    val routeWidthUnverified = L10n(ja = "通路幅：未確認", en = "Path width unconfirmed", zhHant = "通道寬度：未確認", zhHans = "通道宽度：未确认", ko = "통로 폭: 미확인")
    val noPosition = L10n(ja = "現在地を取得できません", en = "Location unavailable", zhHant = "無法取得目前位置", zhHans = "无法获取当前位置", ko = "현재 위치를 가져올 수 없습니다")
    val profile = L10n(ja = "経路の種類", en = "Route type", zhHant = "路線類型", zhHans = "路线类型", ko = "경로 유형")
    val fastest = L10n(ja = "最速", en = "Fastest", zhHant = "最快", zhHans = "最快", ko = "최단 시간")
    val shortest = L10n(ja = "最短", en = "Shortest", zhHant = "最短距離", zhHans = "最短距离", ko = "최단 거리")
    val stepFree = L10n(ja = "段差なし", en = "Step-free", zhHant = "無階梯", zhHans = "无台阶", ko = "계단 없음")
    val preferIndoor = L10n(ja = "屋内を優先", en = "Prefer indoors", zhHant = "優先走室內", zhHans = "优先走室内", ko = "실내 경로 우선")
    val pickStartOnMapPrompt = L10n(ja = "地図で出発地を選択", en = "Choose start on map", zhHant = "在地圖上選擇出發地", zhHans = "在地图上选择出发地", ko = "지도에서 출발지 선택")
    val pickDestinationOnMapPrompt = L10n(ja = "地図で目的地を選択", en = "Choose destination on map", zhHant = "在地圖上選擇目的地", zhHans = "在地图上选择目的地", ko = "지도에서 목적지 선택")
    val confirm = L10n(ja = "決定", en = "Confirm", zhHant = "確定", zhHans = "确定", ko = "확인")
    val pickedPoint = L10n(ja = "地図上の地点", en = "Picked point", zhHant = "地圖上的地點", zhHans = "地图上的地点", ko = "지도 위 지점")
    val selectedPoint = L10n(ja = "指定した場所", en = "Selected point", zhHant = "指定地點", zhHans = "指定地点", ko = "선택한 위치")
    val selectedPointHint = L10n(ja = "地図上でタップした地点です。", en = "A spot you tapped on the map.", zhHant = "您在地圖上點選的地點。", zhHans = "您在地图上点击的地点。", ko = "지도에서 탭한 위치입니다.")
    val directionsHere = L10n(ja = "ここへ案内", en = "Directions here", zhHant = "導航至此處", zhHans = "导航至此处", ko = "여기로 길안내")
    val nextFloor = L10n(ja = "次のフロアへ", en = "Next floor", zhHant = "前往下一樓層", zhHans = "前往下一楼层", ko = "다음 층으로")
    val previousFloor = L10n(ja = "前のフロアへ", en = "Previous floor", zhHant = "返回上一樓層", zhHans = "返回上一楼层", ko = "이전 층으로")
    val pickOffMapToast = L10n(ja = "駅構内の地点に合わせてください", en = "Move the pin onto the station", zhHant = "請將標記移至車站內區域", zhHans = "请将标记移至车站内区域", ko = "핀을 역 구내로 맞춰 주세요")
    val sameEndpointsTitle = L10n(ja = "出発地と目的地が同じです", en = "Start and destination are the same", zhHant = "出發地與目的地相同", zhHans = "出发地与目的地相同", ko = "출발지와 목적지가 같습니다")
    val sameEndpointsBody = L10n(ja = "出発地または目的地を変更してください。", en = "Choose a different start or destination to plan a route.", zhHant = "請變更出發地或目的地以規劃路線。", zhHans = "请更改出发地或目的地以规划路线。", ko = "경로를 탐색하려면 출발지 또는 목적지를 변경해 주세요.")
    val start = L10n(ja = "案内開始", en = "Start", zhHant = "開始導引", zhHans = "开始导航", ko = "안내 시작")
    val stepList = L10n(ja = "経路の詳細", en = "Step by step", zhHant = "詳細路線", zhHans = "详细路线", ko = "상세 경로")
    val noStairs = L10n(ja = "階段・エスカレーターなし", en = "No stairs or escalators", zhHant = "不含樓梯與電扶梯", zhHans = "不含楼梯和自动扶梯", ko = "계단·에스컬레이터 없음")
    val noRouteTitle = L10n(ja = "段差のない経路がありません", en = "No step-free route", zhHant = "找不到無階梯路線", zhHans = "找不到无台阶路线", ko = "계단 없는 경로가 없습니다")
    val noRouteBody = L10n(ja = "この経路で使えるエレベーターがすべて運転休止中です。階段を使う経路へ自動で切り替えることはありません。", en = "Every elevator on this journey is out of service. We will never switch you to stairs automatically.", zhHant = "此路線可用的電梯目前全數暫停服務。系統不會自動改為需要走樓梯的路線。", zhHans = "此路线可用的电梯目前全部暂停服务。系统不会自动切换为需要走楼梯的路线。", ko = "이 경로에서 이용할 수 있는 엘리베이터가 모두 운행 중단되었습니다. 계단을 이용하는 경로로 자동 전환되지 않습니다.")
    val noRouteHelp = L10n(ja = "駅係員がお手伝いします", en = "Station staff can help", zhHant = "站務人員可提供協助", zhHans = "车站工作人员可提供协助", ko = "역무원이 도와드릴 수 있습니다")
    val noRouteGeneric = L10n(ja = "この条件で通れる経路が見つかりません。", en = "No route satisfies this profile.", zhHant = "找不到符合此條件的可行路線。", zhHans = "找不到符合此条件的可行路线。", ko = "이 조건으로 이동할 수 있는 경로를 찾을 수 없습니다.")
    val noRouteFoundTitle = L10n(ja = "経路が見つかりません", en = "No route found", zhHant = "找不到路線", zhHans = "找不到路线", ko = "경로를 찾을 수 없습니다")
    val noRouteFoundBody = L10n(ja = "別の地点または施設を選んでやり直してください。", en = "Choose another point or place and try again.", zhHant = "請選擇其他地點或設施後再試一次。", zhHans = "请选择其他地点或设施后再试一次。", ko = "다른 지점이나 시설을 선택해 다시 시도해 주세요.")
    val remaining = L10n(ja = "残り", en = "Left", zhHant = "剩餘", zhHans = "剩余", ko = "남은 시간")
    val nextStep = L10n(ja = "次へ", en = "Next", zhHant = "下一步", zhHans = "下一步", ko = "다음")
    val prevStep = L10n(ja = "前へ", en = "Back", zhHant = "上一步", zhHans = "上一步", ko = "이전")
    val end = L10n(ja = "終了", en = "End", zhHant = "結束", zhHans = "结束", ko = "종료")
    val moveStartPoint = L10n(ja = "地図で現在地を移動", en = "Move starting point", zhHant = "在地圖上移動目前位置", zhHans = "在地图上移动当前位置", ko = "지도에서 현재 위치 이동")
    val resetStartPoint = L10n(ja = "元の位置に戻す", en = "Reset", zhHant = "重設位置", zhHans = "重置位置", ko = "초기화")
    val pickTeleportPrompt = L10n(ja = "マップ上の施設または通路をタップして現在地を移動", en = "Tap a facility or spot on the map to move your location", zhHant = "點按地圖上的設施或通道以移動您的位置", zhHans = "点击地图上的设施或通道以移动您的位置", ko = "지도에서 시설이나 통로를 눌러 현재 위치를 이동하세요")
    val teleportedToast = L10n(ja = "現在地を移動しました", en = "Starting point moved", zhHant = "已移動目前位置", zhHans = "已移动当前位置", ko = "현재 위치가 이동되었습니다")
    val startPointResetToast = L10n(ja = "現在地を元の位置に戻しました", en = "Starting point reset", zhHant = "已恢復原始位置", zhHans = "已恢复原始位置", ko = "현재 위치가 초기화되었습니다")
    val demoWalkSimulator = L10n(ja = "デモ歩行シミュレーター", en = "Demo Walk Simulator", zhHant = "模擬步行測試器", zhHans = "模拟步行测试器", ko = "데모 보행 시뮬레이터")
    val demoWalkHint = L10n(ja = "案内中の自動歩行・速度・ルート外れやEV休止を再現します。", en = "Simulate live walking, speed, off-route rerouting, and elevator outages.", zhHant = "模擬導引中的自動步行、速度、偏離路線重新規劃與電梯暫停服務。", zhHans = "模拟导航中的自动步行、速度、偏离路线重新规划与电梯暂停服务。", ko = "안내 중 자동 보행, 속도, 경로 이탈 재탐색 및 엘리베이터 운행 중단을 시뮬레이션합니다.")
    val autoDemoWalk = L10n(ja = "案内開始時に自動歩行", en = "Auto-walk on start", zhHant = "開始導引時自動步行", zhHans = "开始导航时自动步行", ko = "안내 시작 시 자동 보행")
    val demoWalkStartHint = L10n(ja = "案内開始後に再生・シーク・再現ツールが使えます。", en = "Start navigation to use playback, scrubbing, and simulation tools.", zhHant = "開始導引後即可使用播放、拖曳進度與模擬工具。", zhHans = "开始导航后即可使用播放、拖动进度和模拟工具。", ko = "안내를 시작하면 재생, 탐색 및 시뮬레이션 도구를 사용할 수 있습니다.")
    val pause = L10n(ja = "一時停止", en = "Pause", zhHant = "暫停", zhHans = "暂停", ko = "일시정지")
    val resume = L10n(ja = "再開", en = "Resume", zhHant = "繼續", zhHans = "继续", ko = "재개")
    val replay = L10n(ja = "もう一度", en = "Replay", zhHant = "重播", zhHans = "重播", ko = "다시 재생")
    val walkSpeed = L10n(ja = "歩行速度", en = "Walk speed", zhHant = "步行速度", zhHans = "步行速度", ko = "보행 속도")
    val overview = L10n(ja = "全体", en = "Overview", zhHant = "總覽", zhHans = "总览", ko = "전체 보기")
    val headingUp = L10n(ja = "進行方向", en = "Heading-up", zhHant = "前進方向朝上", zhHans = "前进方向朝上", ko = "진행 방향")
    val northUpShort = L10n(ja = "北を上", en = "North-up", zhHant = "北方朝上", zhHans = "北方朝上", ko = "북쪽 고정")
    val routeProgress = L10n(ja = "経路の進み具合", en = "Route progress", zhHant = "路線進度", zhHans = "路线进度", ko = "경로 진행률")
    val recenter = L10n(ja = "現在地に戻る", en = "Re-centre", zhHant = "回到目前位置", zhHans = "回到当前位置", ko = "현재 위치로")
    val arrived = L10n(ja = "到着しました", en = "You have arrived", zhHant = "已抵達目的地", zhHans = "已到达目的地", ko = "도착했습니다")
    val arrivedShort = L10n(ja = "到着", en = "Arrived", zhHant = "已抵達", zhHans = "已到达", ko = "도착")
    val viewDetails = L10n(ja = "詳細を見る", en = "View details", zhHant = "查看詳情", zhHans = "查看详情", ko = "상세 보기")
    val options = L10n(ja = "オプション", en = "Options", zhHant = "選項", zhHans = "选项", ko = "옵션")
    val navNow = L10n(ja = "すぐ", en = "Now", zhHant = "立即", zhHans = "立即", ko = "지금")
    val acceptReroute = L10n(ja = "新しい経路へ", en = "Use new route", zhHant = "採用新路線", zhHans = "使用新路线", ko = "새 경로 사용")
    val keepRoute = L10n(ja = "今の経路を維持", en = "Keep current", zhHant = "維持目前路線", zhHans = "保持当前路线", ko = "현재 경로 유지")
    val fareGateChange = L10n(ja = "改札通過が変わります", en = "Changes fare gates", zhHant = "驗票閘門通行方式有變更", zhHans = "检票闸机通行方式有变更", ko = "개찰구 통과 여부가 변경됩니다")
    val switchToFloor = L10n(ja = "に切替", en = "Switch to", zhHant = "切換至", zhHans = "切换至", ko = "전환:")
    val rerouteFromFloor = L10n(ja = "から再検索", en = "Reroute from", zhHant = "從此處重新規劃", zhHans = "从此处重新规划", ko = "경로 재탐색:")
    val takeStairsAlt = L10n(ja = "階段・エスカレーターに変更", en = "Take stairs / escalator", zhHant = "改走樓梯／電扶梯", zhHans = "改走楼梯/自动扶梯", ko = "계단·에스컬레이터로 변경")
    val fixPosition = L10n(ja = "現在地を修正", en = "Fix position", zhHant = "修正目前位置", zhHans = "修正当前位置", ko = "현재 위치 수정")
    val confirmArrival = L10n(ja = "到着を確定", en = "Confirm arrival", zhHant = "確認已抵達", zhHans = "确认已到达", ko = "도착 확인")
    val stepFreeBlockedNav = L10n(ja = "エレベーター休止のため段差なし経路へ変更できません", en = "Step-free route unavailable due to outage", zhHant = "因電梯暫停服務，無法切換至無階梯路線", zhHans = "因电梯暂停服务，无法切换至无台阶路线", ko = "엘리베이터 운행 중단으로 계단 없는 경로로 변경할 수 없습니다")
    val noRouteTripTitle = L10n(ja = "この経路は通行できません", en = "This route is closed", zhHant = "此路線無法通行", zhHans = "此路线无法通行", ko = "이 경로는 통행할 수 없습니다")
    val tryRouteAgain = L10n(ja = "もう一度探す", en = "Try again", zhHant = "重新搜尋", zhHans = "重新搜索", ko = "다시 찾기")
    val doorFront = L10n(ja = "前のドアが開きます", en = "Front doors open", zhHant = "前方車門開啟", zhHans = "前方门开启", ko = "앞쪽 문이 열립니다")
    val doorRear = L10n(ja = "後ろのドアが開きます", en = "Rear doors open", zhHant = "後方車門開啟", zhHans = "后方门开启", ko = "뒤쪽 문이 열립니다")
    val doorLeft = L10n(ja = "左のドアが開きます", en = "Left doors open", zhHant = "左側門開啟", zhHans = "左侧门开启", ko = "왼쪽 문이 열립니다")
    val doorRight = L10n(ja = "右のドアが開きます", en = "Right doors open", zhHant = "右側門開啟", zhHans = "右侧门开启", ko = "오른쪽 문이 열립니다")
    val blockCurrentConnector = L10n(ja = "この設備を避けて迂回", en = "Blocked? Reroute", zhHant = "無法通行？改道繞行", zhHans = "无法通行？绕行路线", ko = "이용 불가? 우회하기")
    val expandFloors = L10n(ja = "全フロアを表示", en = "Show all floors", zhHant = "顯示所有樓層", zhHans = "显示全部楼层", ko = "모든 층 표시")
    val view3d = L10n(ja = "3D表示に切り替え", en = "Switch to 3D", zhHant = "切換至 3D 檢視", zhHans = "切换至 3D 视图", ko = "3D 보기로 전환")
    val view2d = L10n(ja = "2D表示に切り替え", en = "Switch to 2D", zhHant = "切換至 2D 檢視", zhHans = "切换至 2D 视图", ko = "2D 보기로 전환")
    val explode = L10n(ja = "階層の間隔", en = "Floor spread", zhHant = "樓層間距", zhHans = "楼层间距", ko = "층 간격")
    val northUp = L10n(ja = "北を上に戻す", en = "Reset to north", zhHant = "恢復北方朝上", zhHans = "恢复北方朝上", ko = "북쪽 위로 초기화")
    val locate = L10n(ja = "現在地を表示", en = "Show my location", zhHant = "顯示目前位置", zhHans = "显示当前位置", ko = "현재 위치 표시")
    val floorLayers = L10n(ja = "フロア表示", en = "Floor display", zhHant = "樓層顯示", zhHans = "楼层显示", ko = "층 표시")
    val singleFloor = L10n(ja = "1フロア", en = "Single floor", zhHant = "單一樓層", zhHans = "单层显示", ko = "단일 층")
    val floorsAbove = L10n(ja = "上の階", en = "Floors above", zhHant = "較高樓層", zhHans = "上方楼层", ko = "위층")
    val floorsBelow = L10n(ja = "下の階", en = "Floors below", zhHant = "較低樓層", zhHans = "下方楼层", ko = "아래층")
    val allFloorsOpen = L10n(ja = "すべての階を表示", en = "Show all floors", zhHant = "顯示全部樓層", zhHans = "显示所有楼层", ko = "모든 층 보기")
    val floorsGroupAbove = L10n(ja = "上層階", en = "Upper floors", zhHant = "地上樓層", zhHans = "地上楼层", ko = "지상층")
    val floorsGroupGround = L10n(ja = "1階", en = "Ground level", zhHant = "地面層", zhHans = "地面层", ko = "1층")
    val floorsGroupBelow = L10n(ja = "地下", en = "Below ground", zhHant = "地下樓層", zhHans = "地下楼层", ko = "지하층")
    val onRoute = L10n(ja = "経路が通るフロア", en = "on the route", zhHant = "路線行經的樓層", zhHans = "路线途经的楼层", ko = "경로가 지나는 층")
    val stackedFloors = L10n(ja = "全フロア表示中", en = "Shown in All floors", zhHant = "正顯示所有樓層", zhHans = "正显示全部楼层", ko = "전체 층 표시 중")
    val dataPackage = L10n(ja = "駅データ", en = "Station data", zhHant = "車站資料", zhHans = "车站数据", ko = "역 데이터")
    val synthetic = L10n(ja = "合成データ（実在の駅ではありません）", en = "Synthetic fixture (not a real station)", zhHant = "模擬資料（非真實車站）", zhHans = "模拟数据（非真实车站）", ko = "가상 데이터 (실제 역이 아닙니다)")
    val loading = L10n(ja = "読み込み中…", en = "Loading…", zhHant = "載入中…", zhHans = "加载中…", ko = "불러오는 중…")
    val loadFailed = L10n(ja = "読み込めませんでした", en = "Could not load package", zhHant = "無法載入套件", zhHans = "无法加载数据包", ko = "패키지를 불러올 수 없습니다")
    val switchStation = L10n(ja = "駅を切替", en = "Switch station", zhHant = "切換車站", zhHans = "切换车站", ko = "역 전환")
    val floorCountUnit = L10n(ja = "フロア", en = "floors", zhHant = "層樓", zhHans = "层楼", ko = "개 층")
    val sheetHandle = L10n(ja = "シートのつまみ", en = "Sheet grabber", zhHant = "面板拖曳控點", zhHans = "面板拖动手柄", ko = "시트 핸들")
    val sheetNextHeight = L10n(ja = "高さを切り替え", en = "change the sheet's height", zhHant = "切換面板高度", zhHans = "切换面板高度", ko = "시트 높이 전환")
    val sheetExpand = L10n(ja = "シートを広げる", en = "Expand sheet", zhHant = "展開面板", zhHans = "展开面板", ko = "시트 펼치기")
    val sheetCollapse = L10n(ja = "シートを縮める", en = "Collapse sheet", zhHant = "收合面板", zhHans = "收起面板", ko = "시트 접기")
    val prototypeNote = L10n(ja = "ステナビ 試作版 · 表示内容はすべてデモです", en = "Sta.Navi prototype · all content is demo data", zhHant = "Sta.Navi 原型版 · 顯示內容皆為示範資料", zhHans = "Sta.Navi 原型版 · 显示内容均为演示数据", ko = "Sta.Navi 프로토타입 · 표시된 내용은 모두 데모 데이터입니다")
    val bundled = L10n(ja = "同梱（合成）", en = "Bundled (synthetic)", zhHant = "內建（模擬）", zhHans = "内置（模拟）", ko = "내장 (가상)")
    val onDevice = L10n(ja = "端末内", en = "On this device", zhHant = "本機檔案", zhHans = "本地文件", ko = "기기 저장소")
    val pushHint = L10n(ja = "adb push で .knznav をアプリのフォルダに置くと、ここに表示されます。", en = "adb push a .knznav into the app's files folder and it appears here.", zhHant = "透過 adb push 將 .knznav 放入應用程式資料夾後，即會顯示於此處。", zhHans = "通过 adb push 将 .knznav 放入应用文件夹后，即会显示在此处。", ko = "adb push로 .knznav 파일을 앱 폴더에 넣으면 여기에 표시됩니다.")
    val coreInfo = L10n(ja = "コアライブラリ", en = "Core library", zhHant = "核心函式庫", zhHans = "核心库", ko = "코어 라이브러리")
    val categoriesHeader = L10n(ja = "施設をさがす", en = "Browse places", zhHant = "瀏覽設施", zhHans = "浏览设施", ko = "시설 찾아보기")
    val searchResults = L10n(ja = "検索結果", en = "Search results", zhHant = "搜尋結果", zhHans = "搜索结果", ko = "검색 결과")
    val filterThisFloor = L10n(ja = "このフロア", en = "This floor", zhHant = "此樓層", zhHans = "本楼层", ko = "현재 층")
    val filterAll = L10n(ja = "すべて", en = "All", zhHant = "全部", zhHans = "全部", ko = "전체")
    val formatGateOne = L10n(ja = "改札通過", en = "1 ticket gate", zhHant = "經過 1 個驗票閘門", zhHans = "经过 1 个检票闸机", ko = "개찰구 1곳 통과")
    val rerouteOfferPlain = L10n(ja = "新しい経路が利用できます", en = "New route available", zhHant = "有新的路線可用", zhHans = "有新的路线可用", ko = "새로운 경로를 이용할 수 있습니다")
    val voiceGuidance = L10n(ja = "音声案内", en = "Voice guidance", zhHant = "語音導航", zhHans = "语音导航", ko = "음성 안내")
    val voiceOff = L10n(ja = "オフ", en = "Off", zhHant = "關閉", zhHans = "关闭", ko = "끔")
    val voiceAlerts = L10n(ja = "通知のみ", en = "Alerts", zhHant = "僅提醒", zhHans = "仅提醒", ko = "알림만")
    val voiceFull = L10n(ja = "すべて", en = "Full", zhHant = "完整", zhHans = "完整", ko = "전체")
    val voiceAuto = L10n(ja = "自動", en = "Auto", zhHant = "自動", zhHans = "自动", ko = "자동")
    val speakerMuted = L10n(ja = "スピーカー：消音中", en = "Speaker muted", zhHant = "揚聲器已靜音", zhHans = "扬声器已静音", ko = "스피커 음소거됨")
    val headphonesAlerts = L10n(ja = "ヘッドホン接続中：通知のみ", en = "Headphones: alerts only", zhHant = "耳機已連接：僅提醒", zhHans = "耳机已连接：仅提醒", ko = "헤드폰 연결됨: 알림만")
    val haptics = L10n(ja = "振動", en = "Haptics", zhHant = "觸覺回饋", zhHans = "触觉反馈", ko = "햅틱")
    val prepareHaptics = L10n(ja = "事前通知バイブ", en = "Prepare haptics", zhHant = "預備觸覺回饋", zhHans = "预备触觉反馈", ko = "사전 알림 햅틱")
    val feelTurnPatterns = L10n(ja = "曲がる振動を試す", en = "Feel turn patterns", zhHant = "體驗轉彎震動", zhHans = "体验转弯震动", ko = "방향 진동 체험")
    val testTurnLeft = L10n(ja = "左折", en = "Left", zhHant = "左轉", zhHans = "左转", ko = "좌회전")
    val testTurnRight = L10n(ja = "右折", en = "Right", zhHant = "右轉", zhHans = "右转", ko = "우회전")
    val fixMyLocation = L10n(ja = "現在地を修正する", en = "Fix my location", zhHant = "修正我的位置", zhHans = "修正我的位置", ko = "내 위치 수정")
    val fixSheetTitle = L10n(ja = "現在地を修正", en = "Fix location", zhHant = "修正位置", zhHans = "修正位置", ko = "위치 수정")
    val fixSheetHint = L10n(ja = "近くの出口・改札・目印をタップしてください", en = "Tap a nearby exit, gate, or landmark", zhHant = "請點選附近的出口、閘門或地標", zhHans = "请点选附近的出口、闸机或地标", ko = "근처 출구, 개찰구 또는 랜드마크를 탭하세요")
    val signCodeLabel = L10n(ja = "案内表示コード", en = "Sign code", zhHant = "指示牌代碼", zhHans = "指示牌代码", ko = "안내 표지 코드")
    val signCodePlaceholder = L10n(ja = "案内コードを入力（例: A3, EV-2）", en = "Enter sign code (e.g. A3, EV-2)", zhHant = "輸入指示牌代碼（例：A3, EV-2）", zhHans = "输入指示牌代码（例：A3, EV-2）", ko = "표지 코드 입력 (예: A3, EV-2)")
    val signCodeSubmit = L10n(ja = "適用", en = "Apply", zhHant = "套用", zhHans = "应用", ko = "적용")
    val signCodeNotFound = L10n(ja = "この案内コードは見つかりませんでした", en = "Sign code not found in this station", zhHant = "在此車站找不到此指示牌代碼", zhHans = "在此车站找不到此指示牌代码", ko = "이 역에서 해당 표지 코드를 찾을 수 없습니다")
    val paidZone = L10n(ja = "改札内", en = "Inside gates", zhHant = "付費區", zhHans = "付费区", ko = "개찰구 안")
    val freeZone = L10n(ja = "改札外", en = "Outside gates", zhHant = "非付費區", zhHans = "非付费区", ko = "개찰구 밖")
    val liveSensors = L10n(ja = "ライブセンサー", en = "Live sensors", zhHant = "即時感測器", zhHans = "实时传感器", ko = "실시간 센서")
    val tripRecording = L10n(ja = "歩行記録", en = "Trip recording", zhHant = "行程記錄", zhHans = "行程记录", ko = "여행 기록")
    val tripRecordingHint = L10n(ja = "デバッグ用の歩行データを記録します（個人情報は含まれません）", en = "Record walk data for debugging (no personal data included)", zhHant = "記錄步行資料供除錯使用（不包含個人資料）", zhHans = "记录步行数据供调试使用（不包含个人数据）", ko = "디버깅용 보행 데이터를 기록합니다 (개인 정보 미포함)")
    val locationPermission = L10n(ja = "屋外GPSは建物の出入口付近でのみ使用します", en = "Outdoor GPS is used only near building entrances", zhHant = "室外GPS僅在建築物入口附近使用", zhHans = "室外GPS仅在建筑物入口附近使用", ko = "실외 GPS는 건물 출입구 근처에서만 사용됩니다")
    val aboutSection = L10n(ja = "このアプリについて", en = "About", zhHant = "關於本應用程式", zhHans = "关于本应用", ko = "앱 정보")
    val howToUse = L10n(ja = "使い方", en = "How to Use", zhHant = "使用說明", zhHans = "使用说明", ko = "사용 방법")
    val termsOfUse = L10n(ja = "利用規約", en = "Terms of Use", zhHant = "使用條款", zhHans = "使用条款", ko = "이용약관")
    val privacyPolicy = L10n(ja = "プライバシーポリシー", en = "Privacy Policy", zhHant = "隱私權政策", zhHans = "隐私政策", ko = "개인정보 처리방침")
    val contactFeedback = L10n(ja = "お問い合わせ・フィードバック", en = "Contact & Feedback", zhHant = "聯絡與意見回饋", zhHans = "联系与反馈", ko = "문의 및 피드백")
    val openSourceLicences = L10n(ja = "オープンソースライセンス", en = "Open Source Licences", zhHant = "開放原始碼授權", zhHans = "开源许可", ko = "오픈소스 라이선스")
    val appVersion = L10n(ja = "アプリバージョン", en = "App version", zhHant = "應用程式版本", zhHans = "应用版本", ko = "앱 버전")
    val contentVersion = L10n(ja = "コンテンツバージョン", en = "Content version", zhHant = "內容版本", zhHans = "内容版本", ko = "콘텐츠 버전")
    val contentVersionUnloaded = L10n(ja = "未読み込み", en = "Not loaded", zhHant = "尚未載入", zhHans = "未加载", ko = "로드되지 않음")
    val machineTranslationTitle = L10n(ja = "翻訳について", en = "Translation notice", zhHant = "翻譯說明", zhHans = "翻译说明", ko = "번역 안내")
    val machineTranslationNotice = L10n(ja = "この言語の表記には機械支援による翻訳が含まれており、現在確認・見直しを進めています。", en = "Translations for this language are machine-assisted and currently under review.", zhHant = "此語言的介面與資訊包含機器輔助翻譯，目前正進行人工審核與修訂。", zhHans = "此语言的界面与信息包含机器辅助翻译，目前正在进行人工审核与修订。", ko = "이 언어의 번역은 기계 번역을 활용하여 제공되며 현재 검토 및 개선이 진행 중입니다.")
    val legalPlaceholderBadge = L10n(ja = "仮原稿（法務確認前）", en = "Placeholder · Pending legal review", zhHant = "暫定內容 · 尚待法務審核", zhHans = "占位内容 · 待法务审核", ko = "임시 문서 · 법무 검토 예정")
    val termsPlaceholderBody = L10n(ja = "本画面はオフライン確認用の利用規約プレースホルダーです。正式リリース前に法務確認済みの規約本文へ差し替えられます。\n\n1. 本アプリは駅構内などの屋内移動を支援する案内情報を提供します。実際の標識・係員の指示および周囲の安全を優先してください。\n2. 表示されるフロア情報・設備の稼働状況・所要時間は参考値であり、現場の状況と異なる場合があります。\n3. 規約の最終版・改定手続きおよび準拠法に関する条項は、公開前の法務審査にて確定されます。", en = "This document is an offline placeholder for the Terms of Use and is pending legal review before public release.\n\n1. This app provides indoor wayfinding guidance for reference only. Always follow physical signage, staff instructions, and prioritize personal safety.\n2. Floor layouts, facility availability, and estimated walking times are indicative and may differ from on-site conditions.\n3. Final legal terms, update procedures, and governing law clauses will replace this placeholder prior to launch.", zhHant = "本文件為離線預覽用之使用條款暫定內容，正式發布前將經法務審核並替換為正式條文。\n\n1. 本應用程式提供室內導引參考資訊，移動時請優先遵循現場標示、工作人員指示並注意周遭安全。\n2. 樓層配置、設施運作狀態與預估步行時間僅供參考，可能與現場實際情況有所差異。\n3. 正式條款、修訂程序與準據法等規定將於上線前完成法務審核後更新。", zhHans = "本文件为离线预览用的使用条款占位内容，正式发布前将经法务审核并替换为正式条文。\n\n1. 本应用提供室内导航参考信息，通行时请优先遵循现场标识、工作人员指示并注意周围安全。\n2. 楼层布局、设施运行状态与预估步行时间仅供参考，可能与现场实际情况存在差异。\n3. 正式条款、修订流程及适用法律等规定将在上线前完成法务审核后更新。", ko = "이 문서는 오프라인 확인용 이용약관 임시 본문이며, 정식 출시 전 법무 검토를 거쳐 확정본으로 교체됩니다.\n\n1. 본 앱은 실내 길안내 참고 정보를 제공합니다. 이동 시에는 항상 현장 표지판과 안내 직원의 지시 및 주변 안전을 우선해 주세요.\n2. 층별 안내, 시설 운행 상태, 예상 소요 시간은 참고용이며 실제 현장 상황과 다를 수 있습니다.\n3. 최종 약관, 개정 절차 및 준거법 조항은 출시 전 법무 검토를 통해 확정됩니다.")
    val privacyPlaceholderBody = L10n(ja = "本画面はオフライン確認用のプライバシーポリシープレースホルダーです。正式リリース前に法務確認済みの本文へ差し替えられます。\n\n1. 端末内処理：ルート検索・現在地推定・設定の保存は原則として端末内（オフライン）で完結します。\n2. センサー利用：歩数・気圧・位置情報センサーは屋内測位機能の補助にのみ使用され、明示的な操作なしに外部へ送信されません。\n3. データ取り扱いおよびお問い合わせ窓口の詳細は、公開前の法務審査にて確定されます。", en = "This document is an offline placeholder for the Privacy Policy and is pending legal review before public release.\n\n1. On-device processing: Route planning, indoor positioning, and preferences such as language and consent state are stored locally on your device.\n2. Sensor usage: Motion, barometric, and location sensors are used solely to assist indoor positioning and are not transmitted externally without explicit action.\n3. Final data-handling disclosures and privacy contact details will replace this placeholder prior to launch.", zhHant = "本文件為離線預覽用之隱私權政策暫定內容，正式發布前將經法務審核並替換為正式條文。\n\n1. 裝置端處理：路線規劃、室內定位與語言、同意狀態等偏好設定皆於裝置本機離線處理與保存。\n2. 感測器使用：動作、氣壓與定位感測器僅用於輔助室內定位，未經明確操作不會對外傳送。\n3. 正式資料處理說明與隱私聯絡資訊將於上線前完成法務審核後更新。", zhHans = "本文件为离线预览用的隐私政策占位内容，正式发布前将经法务审核并替换为正式条文。\n\n1. 设备端处理：路线规划、室内定位以及语言和同意状态等偏好设置均在设备本地离线处理和保存。\n2. 传感器使用：运动、气压和定位传感器仅用于辅助室内定位，未经明确操作不会向外传输。\n3. 正式数据处理说明及隐私联系信息将在上线前完成法务审核后更新。", ko = "이 문서는 오프라인 확인용 개인정보 처리방침 임시 본문이며, 정식 출시 전 법무 검토를 거쳐 확정본으로 교체됩니다.\n\n1. 기기 내 처리: 경로 탐색, 실내 위치 추정 및 언어·동의 설정은 기본적으로 기기 내부에서 오프라인으로 처리·저장됩니다.\n2. 센서 사용: 모션, 기압 및 위치 센서는 실내 측위 보조 목적에만 사용되며 명시적 동작 없이 외부로 전송되지 않습니다.\n3. 최종 개인정보 처리 항목 및 문의처 안내는 출시 전 법무 검토를 통해 확정됩니다.")
    val contactPlaceholderBody = L10n(ja = "お問い合わせ・フィードバック窓口の案内（プレースホルダー）\n\n正式リリース時には、サポートフォームおよび不具合報告窓口がこちらに表示されます。\n\n現在この画面はオフラインで動作しており、入力内容や端末情報の外部送信は行われません。ご意見・改善提案はプロジェクトのテスト担当窓口まで共有してください。", en = "Support & feedback information (placeholder)\n\nBefore public release, the official support channel and issue-reporting details will be listed here.\n\nThis screen works completely offline and does not transmit any personal or device data. Please share feedback through the project's designated testing channel.", zhHant = "支援與意見回饋說明（暫定內容）\n\n正式發布前，官方支援管道與問題回報方式將顯示於此處。\n\n本畫面完全離線運作，不會傳送任何個人或裝置資料。歡迎透過專案指定的測試管道提供意見與建議。", zhHans = "支持与反馈说明（占位内容）\n\n正式发布前，官方支持渠道与问题反馈方式将显示在此处。\n\n本页面完全离线运行，不会传输任何个人或设备数据。请通过项目指定的测试渠道提交您的意见与建议。", ko = "문의 및 피드백 안내 (임시 문서)\n\n정식 출시 전 공식 지원 채널 및 오류 제보 안내가 이곳에 표시됩니다.\n\n이 화면은 완전히 오프라인으로 동작하며 개인정보나 기기 정보를 외부로 전송하지 않습니다. 의견은 프로젝트의 지정된 테스트 채널로 전달해 주세요.")
    val licencesIntro = L10n(ja = "本アプリは以下のデータ、オープンソースソフトウェアおよびフォントを使用しています。", en = "This application uses the following data, open-source software and fonts.", zhHant = "本應用程式使用以下資料、開放原始碼軟體與字型。", zhHans = "本应用使用以下数据、开源软件与字体。", ko = "본 앱은 다음 데이터, 오픈소스 소프트웨어 및 글꼴을 사용합니다.")
    val consentTitle = L10n(ja = "ご利用にあたって", en = "Before You Start", zhHant = "開始使用前", zhHans = "开始使用前", ko = "시작하기 전에")
    val consentBody = L10n(ja = "利用規約とプライバシーポリシーをご確認のうえ、同意してご利用を開始してください。駅構内では実際の標識と周囲の安全を優先してください。", en = "Please review the Terms of Use and Privacy Policy before continuing. Always follow physical station signage and prioritize safety while walking.", zhHant = "繼續前請先審閱使用條款與隱私權政策。步行時請優先遵循現場標示並注意安全。", zhHans = "继续前请先阅读使用条款与隐私政策。步行时请优先遵循现场标识并注意安全。", ko = "계속하기 전에 이용약관과 개인정보 처리방침을 확인해 주세요. 이동 시에는 항상 현장 표지판과 안전을 우선해 주세요.")
    val agreeAndContinue = L10n(ja = "同意して続ける", en = "Agree & Continue", zhHant = "同意並繼續", zhHans = "同意并继续", ko = "동의하고 계속하기")
    val tutorialTitle = L10n(ja = "ステナビの使い方", en = "How to Use Sta.Navi", zhHant = "Sta.Navi 使用指南", zhHans = "Sta.Navi 使用指南", ko = "Sta.Navi 사용 안내")
    val tutorialSkip = L10n(ja = "スキップ", en = "Skip", zhHant = "略過", zhHans = "跳过", ko = "건너뛰기")
    val tutorialGetStarted = L10n(ja = "はじめる", en = "Get Started", zhHant = "開始使用", zhHans = "开始使用", ko = "시작하기")
    val tutorialPlaceholderCaption = L10n(ja = "イラスト（仮）", en = "Placeholder illustration", zhHant = "暫定示意圖", zhHans = "占位示意图", ko = "임시 일러스트")
    val tutorialCard1Title = L10n(ja = "2D・3Dマップとフロア切替", en = "Indoor 3D/2D Map & Floors", zhHant = "室內 3D/2D 地圖與切換樓層", zhHans = "室内 3D/2D 地图与楼层切换", ko = "실내 3D/2D 지도 및 층 전환")
    val tutorialCard1Body = L10n(ja = "右側のフロアバーで階を切り替え、2D平面図と3D立体表示をワンタップで切り替えられます。", en = "Switch floors with the floor rail and toggle between a clear 2D plan and an oblique 3D view with one tap.", zhHant = "使用右側樓層列快速切換樓層，並可一鍵切換 2D 平面圖與 3D 立體檢視。", zhHans = "使用右侧楼层栏快速切换楼层，并可一键切换 2D 平面图与 3D 立体视图。", ko = "오른쪽 층 선택 바로 층을 전환하고 한 번의 탭으로 2D 평면도와 3D 입체 보기를 오갈 수 있습니다.")
    val tutorialCard2Title = L10n(ja = "段差なし・最短ルート検索", en = "Step-Free & Fastest Routing", zhHant = "無階梯與最快路線規劃", zhHans = "无台阶与最快路线规划", ko = "계단 없음 및 최단 경로 탐색")
    val tutorialCard2Body = L10n(ja = "最短・最速ルートに加え、エレベーター優先の段差なしルートを比べて選べます。", en = "Compare fastest, shortest, and elevator-based step-free routes before you start walking.", zhHant = "出發前可比較最快、最短以及優先使用電梯的無階梯路線。", zhHans = "出发前可比较最快、最短以及优先使用电梯的无台阶路线。", ko = "출발 전에 최단·최속 경로와 엘리베이터 우선 계단 없는 경로를 비교해 선택할 수 있습니다.")
    val tutorialCard3Title = L10n(ja = "ターンバイターン案内と階層移動", en = "Turn-by-Turn & Floor Transitions", zhHant = "逐向導引與跨樓層移動", zhHans = "逐向导航与跨楼层通行", ko = "턴바이턴 안내 및 층간 이동")
    val tutorialCard3Body = L10n(ja = "曲がり角や改札、エレベーター・エスカレーターでの階層移動を分かりやすく案内します。", en = "Follow clear step-by-step guidance across turns, ticket gates, elevators, and escalators.", zhHant = "清楚引導每個轉彎、驗票閘門，以及電梯與電扶梯的跨樓層移動。", zhHans = "清晰引导每个转弯、检票闸机，以及电梯与扶梯的跨楼层通行。", ko = "회전 지점, 개찰구, 엘리베이터 및 에스컬레이터 층간 이동을 단계별로 명확하게 안내합니다.")
    val tutorialCard4Title = L10n(ja = "現在地表示と「現在地を修正」", en = "Live Position & Fix My Position", zhHant = "即時定位與手動修正位置", zhHans = "实时定位与手动修正位置", ko = "실시간 위치 및 내 위치 수정")
    val tutorialCard4Body = L10n(ja = "屋内測位で現在地を追跡します。ずれを感じたときは「現在地を修正」から近くの目印や地図上のピンで補正できます。", en = "Track your location indoors and use \"Fix my position\" anytime to snap to a nearby landmark or drop a manual pin on the map.", zhHant = "在室內即時追蹤您的位置；若定位偏移，可隨時透過「修正目前位置」選擇附近地標或在地圖上手動標記。", zhHans = "在室内实时追踪您的位置；若定位偏移，可随时通过“修正当前位置”选择附近地标或在地图上手动标记。", ko = "실내에서 현재 위치를 추적하며, 위치가 어긋날 때는 언제든 '내 위치 수정'에서 가까운 랜드마크나 지도 핀으로 보정할 수 있습니다.")
    val developerSection = L10n(ja = "開発者", en = "Developer", zhHant = "開發人員", zhHans = "开发者", ko = "개발자")
    val developerDebugOnlyHint = L10n(ja = "デバッグビルド専用ツール（リリースビルドでは非表示）", en = "Debug builds only · hidden in release builds", zhHant = "僅限除錯建置 · 正式版本不顯示", zhHans = "仅限调试构建 · 正式版本不显示", ko = "디버그 빌드 전용 · 릴리스 빌드에서는 숨겨집니다")
    val q8UnreviewedInspector = L10n(ja = "未確認翻訳キー（Q8）", en = "Unreviewed translations (Q8)", zhHant = "未審核翻譯鍵值（Q8）", zhHans = "未审核翻译键值（Q8）", ko = "미검토 번역 키 (Q8)")
    val q8AllReviewed = L10n(ja = "この言語に未確認キーはありません", en = "No unreviewed keys for this language", zhHant = "此語言沒有未審核的鍵值", zhHans = "此语言没有未审核的键值", ko = "이 언어에는 미검토 키가 없습니다")
    val dialogOk = L10n(ja = "OK", en = "OK", zhHant = "確定", zhHans = "确定", ko = "확인")
    val noPositionBody = L10n(ja = "現在地が設定されていません。近くの改札や目印から位置を設定できます。", en = "Your current location is not set yet. Pick a nearby gate or landmark to set where you are.", zhHant = "尚未設定目前位置，請從附近的閘門或地標選擇您所在的位置。", zhHans = "尚未设置当前位置，请从附近的闸机或地标选择您所在的位置。", ko = "현재 위치가 아직 설정되지 않았습니다. 가까운 개찰구나 랜드마크에서 위치를 지정할 수 있습니다.")
    val pickWhereIAm = L10n(ja = "現在地を選ぶ", en = "Pick where I am", zhHant = "選擇目前位置", zhHans = "选择当前位置", ko = "현재 위치 선택")
    val positionUpdatedToast = L10n(ja = "現在地を更新しました", en = "Position updated", zhHant = "已更新目前位置", zhHans = "已更新当前位置", ko = "현재 위치가 업데이트되었습니다")
    val zoneConfirmedToast = L10n(ja = "改札エリアを確認しました", en = "Zone confirmed", zhHant = "已確認閘門區域", zhHans = "已确认闸机区域", ko = "개찰구 구역이 확인되었습니다")
    val zoneAmbiguousPrompt = L10n(ja = "改札内・改札外のどちらにいますか？", en = "Inside or outside the gates?", zhHant = "您在閘門內還是閘門外？", zhHans = "您在闸机内还是闸机外？", ko = "개찰구 안과 밖 중 어디에 계신가요?")
    val zoneAmbiguousBody = L10n(ja = "現在地が改札付近のため、エリアを選択すると経路案内が正確になります。", en = "Your position is near the fare gates. Confirm which side you are on for accurate routing.", zhHant = "目前位置靠近閘門，確認所在區域可提供更準確的路線導引。", zhHans = "当前位置靠近闸机，确认所在区域可提供更准确的路线引导。", ko = "현재 위치가 개찰구 부근입니다. 정확한 길안내를 위해 구역을 선택해 주세요.")
    val positionApproximate = L10n(ja = "おおよその位置", en = "Approximate", zhHant = "大約位置", zhHans = "大约位置", ko = "대략적 위치")
    val positionAmbiguous = L10n(ja = "要確認", en = "Ambiguous", zhHant = "待確認", zhHans = "待确认", ko = "확인 필요")
    val loadingStation = L10n(ja = "駅データを読み込み中…", en = "Loading station…", zhHant = "正在載入車站資料…", zhHans = "正在加载车站数据…", ko = "역 데이터를 불러오는 중…")
    val clearPosition = L10n(ja = "現在地をクリア（未測位）", en = "Clear location (no position)", zhHant = "清除目前位置（無定位）", zhHans = "清除当前位置（无定位）", ko = "현재 위치 지우기 (위치 없음)")
    val clearPositionConfirm = L10n(ja = "現在地をクリアしますか？徒歩時間の表示が非表示になり、出発地の選択が必要になります。", en = "Clear your current location? Walking times will be hidden and routes will ask for a starting point.", zhHant = "確定要清除目前位置嗎？清除後將隱藏步行時間，規劃路線時需手動選擇出發地。", zhHans = "确定要清除当前位置吗？清除后将隐藏步行时间，规划路线时需手动选择出发地。", ko = "현재 위치를 지우시겠습니까? 도보 시간이 숨겨지며 경로 탐색 시 출발지를 직접 선택해야 합니다.")
    val showDemoControls = L10n(ja = "デモ操作を表示", en = "Show demo controls", zhHant = "顯示模擬控制", zhHans = "显示模拟控制", ko = "데모 컨트롤 표시")
    val routeEnded = L10n(ja = "案内を終了しました", en = "Route ended", zhHant = "已結束導航", zhHans = "已结束导航", ko = "안내가 종료되었습니다")
    val sensorPermissionDenied = L10n(ja = "位置情報または身体活動の許可が必要です", en = "Location or motion permission is required for live sensors", zhHant = "啟用即時感測器需要位置或活動權限", zhHans = "启用实时传感器需要位置或活动权限", ko = "실시간 센서를 사용하려면 위치 또는 동작 권한이 필요합니다")
    val openSettings = L10n(ja = "設定を開く", en = "Open Settings", zhHant = "開啟設定", zhHans = "打开设置", ko = "설정 열기")
    val fieldDiagnosticsSection = L10n(ja = "フィールド診断", en = "Field Diagnostics", zhHant = "現場診斷", zhHans = "现场诊断", ko = "현장 진단")
    val recordFieldTrace = L10n(ja = "フィールドトレースを記録", en = "Record field trace", zhHant = "記錄現場軌跡", zhHans = "记录现场轨迹", ko = "현장 트레이스 기록")
    val exportLastTrace = L10n(ja = "直近のトレースを共有", en = "Export last trace", zhHant = "匯出最近一次軌跡", zhHans = "导出最近一次轨迹", ko = "최근 트레이스 내보내기")
    val fieldTraceHint = L10n(ja = "歩行検証用にセンサー値と位置スナップショットを端末内のみに JSONL 形式で保存します。", en = "Records sensors, position snapshots, and checkpoints locally on-device as JSONL for walk analysis.", zhHant = "僅在本機以 JSONL 格式記錄感測器、位置快照與標記點，供步行分析使用。", zhHans = "仅在本地以 JSONL 格式记录传感器、位置快照与标记点，供步行分析使用。", ko = "보행 분석을 위해 센서, 위치 스냅샷, 체크포인트를 기기 내부에만 JSONL 형식으로 기록합니다.")
    val fieldToolsUnlockedToast = L10n(ja = "フィールド診断を有効にしました", en = "Field Diagnostics unlocked", zhHant = "已啟用現場診斷", zhHans = "已启用现场诊断", ko = "현장 진단이 활성화되었습니다")
    val fieldTraceMark = L10n(ja = "記録点", en = "Mark", zhHant = "標記", zhHans = "标记", ko = "마크")
    val fieldTraceStop = L10n(ja = "トレース記録を停止", en = "Stop recording", zhHant = "停止記錄", zhHans = "停止记录", ko = "기록 중지")
    val fieldTraceRecordingLabel = L10n(ja = "フィールドトレース記録中", en = "Recording field trace", zhHant = "正在記錄現場軌跡", zhHans = "正在记录现场轨迹", ko = "현장 트레이스 기록 중")

    fun showInsideGates(count: Int): L10n = L10n(ja = "改札内の${count}件を表示", en = "Show ${count} inside the gates", zhHant = "顯示閘門內的 ${count} 個地點", zhHans = "显示闸机内的 ${count} 个地点", ko = "개찰구 안 ${count}곳 표시")
    fun showOutsideGates(count: Int): L10n = L10n(ja = "改札外の${count}件を表示", en = "Show ${count} outside the gates", zhHant = "顯示閘門外的 ${count} 個地點", zhHans = "显示闸机外的 ${count} 个地点", ko = "개찰구 밖 ${count}곳 표시")
    fun showOtherFloors(count: Int): L10n = L10n(ja = "ほかの階の${count}件を表示", en = "Show ${count} on other floors", zhHant = "顯示其他樓層的 ${count} 個地點", zhHans = "显示其他楼层的 ${count} 个地点", ko = "다른 층 ${count}곳 표시")
    fun explodeLimited(n: Int, k: String): L10n = L10n(ja = "${n}フロアは${k}倍まで", en = "Up to ${k}× for ${n} floors", zhHant = "${n} 個樓層最多展開 ${k}×", zhHans = "${n} 个楼层最多展开 ${k}×", ko = "${n}개 층은 최대 ${k}×")
    fun floorsGap(a: String, b: String): L10n = L10n(ja = "${a}〜${b}の間の階なし", en = "No floors between ${a} and ${b}", zhHant = "${a} 與 ${b} 之間無其他樓層", zhHans = "${a} 与 ${b} 之间无其他楼层", ko = "${a}과(와) ${b} 사이에 층 없음")
    fun walkMinutes(minutes: Int): L10n = L10n(ja = "徒歩${minutes}分", en = "${minutes} min", zhHant = "步行 ${minutes} 分鐘", zhHans = "步行 ${minutes} 分钟", ko = "도보 ${minutes}분")
    fun resultCountOne(count: Int): L10n = L10n(ja = "${count}件", en = "${count} place", zhHant = "${count} 個地點", zhHans = "${count} 个地点", ko = "${count}곳")
    fun resultCountOther(count: Int): L10n = L10n(ja = "${count}件", en = "${count} places", zhHant = "${count} 個地點", zhHans = "${count} 个地点", ko = "${count}곳")
    fun formatMinutes(m: Int): L10n = L10n(ja = "${m}分", en = "${m} min", zhHant = "${m} 分鐘", zhHans = "${m} 分钟", ko = "${m}분")
    fun formatRemaining(time: String): L10n = L10n(ja = "残り ${time}", en = "${time}", zhHant = "剩餘 ${time}", zhHans = "剩余 ${time}", ko = "남은 시간 ${time}")
    fun formatArrival(hhmm: String): L10n = L10n(ja = "${hhmm} 着", en = "arrive ${hhmm}", zhHant = "${hhmm} 抵達", zhHans = "${hhmm} 到达", ko = "${hhmm} 도착")
    fun formatGateMany(count: Int): L10n = L10n(ja = "改札 ${count}か所", en = "${count} ticket gates", zhHant = "經過 ${count} 個驗票閘門", zhHans = "经过 ${count} 个检票闸机", ko = "개찰구 ${count}곳 통과")
    fun rerouteOfferDelta(sign: String, mins: Int): L10n = L10n(ja = "別ルートがあります (${sign}${mins}分)", en = "New route available (${sign}${mins} min)", zhHant = "有替代路線（${sign}${mins} 分鐘）", zhHans = "有替代路线（${sign}${mins} 分钟）", ko = "다른 경로 있음 (${sign}${mins}분)")
    fun wrongFloorHeadline(observed: String, expected: String): L10n = L10n(ja = "現在 ${observed} のようです（経路は ${expected}）", en = "On ${observed} · route continues on ${expected}", zhHant = "目前似乎位於 ${observed}（路線在 ${expected}）", zhHans = "当前似乎位于 ${observed}（路线在 ${expected}）", ko = "현재 ${observed}에 있는 것 같습니다 (경로는 ${expected})")
    fun switchToFloorLabel(floor: String): L10n = L10n(ja = "${floor}に切替", en = "Switch to ${floor}", zhHant = "切換至 ${floor}", zhHans = "切换至 ${floor}", ko = "${floor}(으)로 전환")
    fun rerouteFromFloorLabel(floor: String): L10n = L10n(ja = "${floor}から再検索", en = "Reroute from ${floor}", zhHant = "從 ${floor} 重新規劃", zhHans = "从 ${floor} 重新规划", ko = "${floor}에서 경로 재탐색")
    fun elevatorWaitPrompt(seconds: Int): L10n = L10n(ja = "エレベーター待ち ${seconds}秒", en = "Waiting for elevator (${seconds}s)", zhHant = "等候電梯已 ${seconds} 秒", zhHans = "等候电梯已 ${seconds} 秒", ko = "엘리베이터 대기 ${seconds}초")
    fun wrongStopBadge(observed: String, target: String): L10n = L10n(ja = "${observed}（途中階）· ${target}まで乗ったまま", en = "This is ${observed} · stay on for ${target}", zhHant = "目前為 ${observed}（中途樓層）· 請續搭至 ${target}", zhHans = "当前为 ${observed}（中途楼层）· 请继续乘坐至 ${target}", ko = "${observed}(중간층) · ${target}까지 계속 탑승")
    fun arrivedOnFloor(floor: String): L10n = L10n(ja = "${floor}に到着", en = "Arrived on ${floor}", zhHant = "已抵達${floor}", zhHans = "已到达${floor}", ko = "${floor}에 도착")
    fun contentVersionFormat(schema: String, gen: Int): L10n = L10n(ja = "スキーマ ${schema} · 世代 ${gen}", en = "Schema ${schema} · Gen ${gen}", zhHant = "結構版本 ${schema} · 世代 ${gen}", zhHans = "结构版本 ${schema} · 世代 ${gen}", ko = "스키마 ${schema} · 세대 ${gen}")
    fun q8UnreviewedCount(count: Int): L10n = L10n(ja = "${count} 件の未確認キー", en = "${count} unreviewed keys", zhHant = "${count} 個未審核鍵值", zhHans = "${count} 个未审核键值", ko = "미검토 키 ${count}개")

    fun resultCount(count: Int, lang: Lang): String =
        (if (count == 1) resultCountOne(count) else resultCountOther(count)).get(lang)

    /** Languages carrying machine-assisted translations under review (for About disclosure). */
    val machineTranslatedLangs: Set<Lang> = setOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko)

    /** True when [lang] carries machine-assisted UI strings requiring an About disclosure. */
    fun hasMachineTranslations(lang: Lang): Boolean = lang in machineTranslatedLangs

    /**
     * Q8 debug-only inventory of UI string keys carrying machine/initial-draft translations
     * not yet reviewed by native speakers. Empty in release builds; never render in release UI.
     */
    val unreviewedStringKeys: Map<String, List<Lang>> = if (BuildConfig.DEBUG) mapOf(
        "appName" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "journeyScheduled" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "journeyTimes" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "journeyCheckClock" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "toeiCredit" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "mlitRailCredit" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "searchPlaceholder" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "back" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "cancel" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "close" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "menu" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "language" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "switchLang" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "here" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "youAreHere" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "filterPaid" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "filterFree" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "min" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "lessThanMin" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "floor" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "floors" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "allFloors" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noResults" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noResultsHint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noMatchFilters" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "resetFilters" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "sameSideOfGates" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "showInsideGates" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "showOutsideGates" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "showOtherFloors" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "filterAccessible" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "pickOnMap" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "undo" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "done" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "outsideStationNote" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "route" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "go" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "goHere" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "startHere" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "stepFreeAccess" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "from" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "to" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "swapEndpoints" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "chooseDestination" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "chooseStart" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "originPrompt" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "destinationPrompt" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "routeStaleOverlay" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "routeWidthUnverified" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noPosition" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "profile" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "fastest" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "shortest" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "stepFree" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "preferIndoor" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "pickStartOnMapPrompt" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "pickDestinationOnMapPrompt" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "confirm" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "pickedPoint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "selectedPoint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "selectedPointHint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "directionsHere" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "nextFloor" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "previousFloor" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "pickOffMapToast" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "sameEndpointsTitle" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "sameEndpointsBody" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "start" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "stepList" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noStairs" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noRouteTitle" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noRouteBody" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noRouteHelp" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noRouteGeneric" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noRouteFoundTitle" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noRouteFoundBody" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "remaining" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "nextStep" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "prevStep" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "end" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "moveStartPoint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "resetStartPoint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "pickTeleportPrompt" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "teleportedToast" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "startPointResetToast" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "demoWalkSimulator" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "demoWalkHint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "autoDemoWalk" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "demoWalkStartHint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "pause" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "resume" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "replay" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "walkSpeed" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "overview" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "headingUp" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "northUpShort" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "routeProgress" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "recenter" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "arrived" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "arrivedShort" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "viewDetails" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "options" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "navNow" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "acceptReroute" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "keepRoute" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "fareGateChange" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "switchToFloor" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "rerouteFromFloor" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "takeStairsAlt" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "fixPosition" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "confirmArrival" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "stepFreeBlockedNav" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noRouteTripTitle" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tryRouteAgain" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "doorFront" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "doorRear" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "doorLeft" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "doorRight" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "blockCurrentConnector" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "expandFloors" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "view3d" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "view2d" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "explode" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "northUp" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "locate" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "floorLayers" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "singleFloor" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "explodeLimited" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "floorsAbove" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "floorsBelow" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "floorsGap" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "allFloorsOpen" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "floorsGroupAbove" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "floorsGroupGround" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "floorsGroupBelow" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "onRoute" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "stackedFloors" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "dataPackage" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "synthetic" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "loading" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "loadFailed" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "switchStation" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "floorCountUnit" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "sheetHandle" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "sheetNextHeight" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "sheetExpand" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "sheetCollapse" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "prototypeNote" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "bundled" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "onDevice" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "pushHint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "coreInfo" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "categoriesHeader" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "searchResults" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "filterThisFloor" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "filterAll" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "walkMinutes" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "resultCountOne" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "resultCountOther" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "formatMinutes" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "formatRemaining" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "formatArrival" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "formatGateOne" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "formatGateMany" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "rerouteOfferDelta" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "rerouteOfferPlain" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "wrongFloorHeadline" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "switchToFloorLabel" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "rerouteFromFloorLabel" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "elevatorWaitPrompt" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "wrongStopBadge" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "voiceGuidance" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "voiceOff" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "voiceAlerts" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "voiceFull" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "voiceAuto" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "speakerMuted" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "headphonesAlerts" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "haptics" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "prepareHaptics" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "feelTurnPatterns" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "testTurnLeft" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "testTurnRight" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "arrivedOnFloor" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "fixMyLocation" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "fixSheetTitle" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "fixSheetHint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "signCodeLabel" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "signCodePlaceholder" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "signCodeSubmit" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "signCodeNotFound" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "paidZone" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "freeZone" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "liveSensors" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tripRecording" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tripRecordingHint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "locationPermission" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "aboutSection" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "howToUse" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "termsOfUse" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "privacyPolicy" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "contactFeedback" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "openSourceLicences" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "appVersion" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "contentVersion" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "contentVersionFormat" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "contentVersionUnloaded" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "machineTranslationTitle" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "machineTranslationNotice" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "legalPlaceholderBadge" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "termsPlaceholderBody" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "privacyPlaceholderBody" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "contactPlaceholderBody" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "licencesIntro" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "consentTitle" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "consentBody" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "agreeAndContinue" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tutorialTitle" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tutorialSkip" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tutorialGetStarted" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tutorialPlaceholderCaption" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tutorialCard1Title" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tutorialCard1Body" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tutorialCard2Title" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tutorialCard2Body" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tutorialCard3Title" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tutorialCard3Body" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tutorialCard4Title" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "tutorialCard4Body" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "developerSection" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "developerDebugOnlyHint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "q8UnreviewedInspector" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "q8UnreviewedCount" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "q8AllReviewed" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "dialogOk" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "noPositionBody" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "pickWhereIAm" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "positionUpdatedToast" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "zoneConfirmedToast" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "zoneAmbiguousPrompt" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "zoneAmbiguousBody" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "positionApproximate" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "positionAmbiguous" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "loadingStation" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "clearPosition" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "clearPositionConfirm" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "showDemoControls" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "routeEnded" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "sensorPermissionDenied" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "openSettings" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "fieldDiagnosticsSection" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "recordFieldTrace" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "exportLastTrace" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "fieldTraceHint" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "fieldToolsUnlockedToast" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "fieldTraceMark" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "fieldTraceStop" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "fieldTraceRecordingLabel" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.restroom" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.locker" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.elevator" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.escalator" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.stairs" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.gate" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.food" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.platform" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.exit" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.shop" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.info" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.firstaid" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
        "category.other" to listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko),
    ) else emptyMap()
}

/** Category names for a POI's `category`, generated from `i18n/strings.json`. */
fun categoryLabel(category: String): L10n = when (category) {
    "restroom", "toilet" -> L10n(ja = "トイレ", en = "Restrooms", zhHant = "廁所", zhHans = "洗手间", ko = "화장실")
    "locker", "coinlocker" -> L10n(ja = "コインロッカー", en = "Coin lockers", zhHant = "寄物櫃", zhHans = "寄存柜", ko = "물품보관함")
    "elevator" -> L10n(ja = "エレベーター", en = "Elevators", zhHant = "電梯", zhHans = "电梯", ko = "엘리베이터")
    "escalator" -> L10n(ja = "エスカレーター", en = "Escalator", zhHant = "電扶梯", zhHans = "自动扶梯", ko = "에스컬레이터")
    "stairs" -> L10n(ja = "階段", en = "Stairs", zhHant = "樓梯", zhHans = "楼梯", ko = "계단")
    "gate", "faregate" -> L10n(ja = "改札", en = "Ticket gates", zhHant = "驗票閘門", zhHans = "检票闸机", ko = "개찰구")
    "food", "restaurant", "cafe" -> L10n(ja = "カフェ・食事", en = "Cafes & food", zhHant = "咖啡・餐飲", zhHans = "咖啡·餐饮", ko = "카페·식사")
    "platform" -> L10n(ja = "のりば", en = "Platforms", zhHant = "月台", zhHans = "站台", ko = "승강장")
    "exit", "entrance" -> L10n(ja = "出口", en = "Exits", zhHant = "出口", zhHans = "出口", ko = "출구")
    "shop", "retail" -> L10n(ja = "ショップ", en = "Shops", zhHant = "商店", zhHans = "商店", ko = "상점")
    "info", "information", "ticketing" -> L10n(ja = "案内・きっぷ", en = "Info & tickets", zhHant = "服務台・票務", zhHans = "咨询·票务", ko = "안내·승차권")
    "firstaid" -> L10n(ja = "救護", en = "First aid", zhHant = "急救站", zhHans = "急救站", ko = "구호실")
    else -> L10n(ja = "施設", en = "Place", zhHant = "設施", zhHans = "设施", ko = "시설")
}

/** All static keys of [Str], for the completeness and parity tests. */
internal fun allStrings(): List<Pair<String, L10n>> =
    Str::class.java.declaredFields.filter { it.type == L10n::class.java }.map { f ->
        f.isAccessible = true
        f.name to f.get(Str) as L10n
    }

fun L10n.t(lang: Lang): String = get(lang)
