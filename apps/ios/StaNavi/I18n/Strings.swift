// GENERATED FROM i18n/strings.json — DO NOT EDIT BY HAND
// Regenerate with: node scripts/gen-strings.mjs

/// Five-language UI copy generated from `i18n/strings.json` (shared single source of truth
/// across Web, Android, and iOS). Every key ships in `ja`, `en`, `zh-Hant`, `zh-Hans`, and `ko`.
enum Str {
    static let appName = L10n("ステナビ", "Sta.Navi", zhHant: "Sta.Navi", zhHans: "Sta.Navi", ko: "Sta.Navi")
    static let journeyScheduled = L10n("時刻表", "Scheduled", zhHant: "依時刻表", zhHans: "按时刻表", ko: "시간표 기준")
    static let journeyTimes = L10n("発車時刻（日本時間）", "Departures (JST)", zhHant: "發車時間（日本時間）", zhHans: "发车时间（日本时间）", ko: "출발 시각(일본 시간)")
    static let journeyCheckClock = L10n("駅の時計をご確認ください。", "Check the station clock.", zhHant: "請核對車站的時鐘。", zhHans: "请核对车站的时钟。", ko: "역의 시계를 확인하세요.")
    static let toeiCredit = L10n("列車情報：東京都交通局・公共交通オープンデータ協議会（CC BY 4.0）のデータを加工して使用しています。本アプリに関するお問い合わせに交通事業者はお答えできません。", "Train information: processed data from 東京都交通局・公共交通オープンデータ協議会 (Toei / ODPT), CC BY 4.0. Transport operators do not answer inquiries about this app.", zhHant: "列車資訊：本應用程式使用經處理的東京都交通局・公共交通オープンデータ協議会資料（CC BY 4.0）。交通營運單位不受理有關本應用程式的查詢。", zhHans: "列车信息：本应用使用经处理的東京都交通局・公共交通オープンデータ協議会数据（CC BY 4.0）。交通运营方不受理有关本应用的咨询。", ko: "열차 정보: 東京都交通局・公共交通オープンデータ協議会의 데이터(CC BY 4.0)를 가공하여 사용합니다. 운송 사업자는 이 앱에 관한 문의에 답변하지 않습니다.")
    static let mlitRailCredit = L10n("鉄道路線：国土交通省の国土数値情報「鉄道データ」（N02-24、CC BY 4.0）を加工して使用しています。", "Rail lines: processed National Land Numerical Information railway data (N02-24) from Japan’s Ministry of Land, Infrastructure, Transport and Tourism (MLIT), CC BY 4.0.", zhHant: "鐵路路線：使用經處理的日本國土交通省國土數值資訊鐵路資料（N02-24，CC BY 4.0）。", zhHans: "铁路线路：使用经处理的日本国土交通省国土数值信息铁路数据（N02-24，CC BY 4.0）。", ko: "철도 노선: 일본 국토교통성의 국토 수치 정보 철도 데이터(N02-24, CC BY 4.0)를 가공하여 사용합니다.")
    static let searchPlaceholder = L10n("店・設備・のりばを検索", "Search this station", zhHant: "搜尋商店、設施、月台", zhHans: "搜索商店、设施、站台", ko: "매장·시설·승강장 검색")
    static let back = L10n("戻る", "Back", zhHant: "返回", zhHans: "返回", ko: "뒤로")
    static let cancel = L10n("キャンセル", "Cancel", zhHant: "取消", zhHans: "取消", ko: "취소")
    static let close = L10n("閉じる", "Close", zhHant: "關閉", zhHans: "关闭", ko: "닫기")
    static let menu = L10n("メニュー", "Menu", zhHant: "選單", zhHans: "菜单", ko: "메뉴")
    static let language = L10n("言語", "Language", zhHant: "語言", zhHans: "语言", ko: "언어")
    static let switchLang = L10n("Switch to English", "日本語に切り替え", zhHant: "切換語言", zhHans: "切换语言", ko: "언어 전환")
    static let here = L10n("現在地", "Current location", zhHant: "目前位置", zhHans: "当前位置", ko: "현재 위치")
    static let youAreHere = L10n("現在地", "You are here", zhHant: "您在這裡", zhHans: "您在这里", ko: "현재 위치")
    static let filterPaid = L10n("改札内", "Inside gates", zhHant: "閘門內", zhHans: "闸机内", ko: "개찰구 안")
    static let filterFree = L10n("改札外", "Outside gates", zhHant: "閘門外", zhHans: "闸机外", ko: "개찰구 밖")
    static let min = L10n("分", "min", zhHant: "分鐘", zhHans: "分钟", ko: "분")
    static let lessThanMin = L10n("1分未満", "< 1 min", zhHant: "未滿 1 分鐘", zhHans: "不足 1 分钟", ko: "1분 미만")
    static let floor = L10n("フロア", "Floor", zhHant: "樓層", zhHans: "楼层", ko: "층")
    static let floors = L10n("フロア切り替え", "Floor switcher", zhHant: "切換樓層", zhHans: "切换楼层", ko: "층 전환")
    static let allFloors = L10n("全フロア", "All floors", zhHant: "所有樓層", zhHans: "全部楼层", ko: "전체 층")
    static let noResults = L10n("見つかりませんでした", "Nothing found", zhHant: "找不到相關結果", zhHans: "未找到相关结果", ko: "검색 결과가 없습니다")
    static let noResultsHint = L10n("ひらがな・英語でも検索できます。「といれ」「locker」「かいさつ」など。", "Try another word — kana and English both work: \"toilet\", \"locker\", \"といれ\".", zhHant: "試試其他關鍵字，支援中文、英文與日文假名，例如「廁所」、「電梯」、「toilet」。", zhHans: "试试其他关键词，支持中文、英文和日文假名，例如“洗手间”、“电梯”、“toilet”。", ko: "다른 검색어를 입력해 보세요. 한국어, 영어, 일본어 모두 지원합니다 (예: 화장실, 엘리베이터, toilet).")
    static let noMatchFilters = L10n("条件に合う施設がありません", "No places match these filters", zhHant: "沒有符合篩選條件的設施", zhHans: "没有符合筛选条件的设施", ko: "조건에 맞는 시설이 없습니다")
    static let resetFilters = L10n("条件をリセット", "Reset filters", zhHant: "重設篩選條件", zhHans: "重置筛选条件", ko: "필터 초기화")
    static let sameSideOfGates = L10n("改札を出ずに行けます", "Same side of the gates", zhHant: "免出驗票閘門即可抵達", zhHans: "无需经过检票闸机", ko: "개찰구를 통과하지 않고 이동 가능")
    static let filterAccessible = L10n("バリアフリー", "Accessible", zhHant: "無障礙", zhHans: "无障碍", ko: "배리어프리")
    static let pickOnMap = L10n("地図上で選択", "Pick on map", zhHant: "在地圖上選擇", zhHans: "在地图上选择", ko: "지도에서 선택")
    static let undo = L10n("元に戻す", "Undo", zhHant: "復原", zhHans: "撤销", ko: "실행 취소")
    static let done = L10n("完了", "Done", zhHant: "完成", zhHans: "完成", ko: "완료")
    static let outsideStationNote = L10n("駅構外エリア・周辺案内", "Outside station area", zhHant: "車站站外區域與周邊導覽", zhHans: "车站站外区域与周边导览", ko: "역 외부 구역·주변 안내")
    static let route = L10n("経路", "Route", zhHant: "路線", zhHans: "路线", ko: "경로")
    static let go = L10n("案内", "Go", zhHant: "前往", zhHans: "前往", ko: "안내")
    static let goHere = L10n("ここへ行く", "Directions", zhHant: "路線導引", zhHans: "路线导航", ko: "길찾기")
    static let startHere = L10n("ここから出発", "Start from here", zhHant: "從這裡出發", zhHans: "从这里出发", ko: "여기서 출발")
    static let stepFreeAccess = L10n("段差なしで行けます", "Step-free access", zhHant: "可無階梯抵達", zhHans: "可无台阶到达", ko: "계단 없이 이동 가능")
    static let from = L10n("出発", "From", zhHant: "出發", zhHans: "出发", ko: "출발")
    static let to = L10n("到着", "To", zhHant: "抵達", zhHans: "到达", ko: "도착")
    static let swapEndpoints = L10n("出発と到着を入れ替え", "Swap start and destination", zhHant: "交換出發與抵達", zhHans: "交换出发与到达", ko: "출발지와 도착지 바꾸기")
    static let chooseDestination = L10n("目的地を選択", "Choose destination", zhHant: "選擇目的地", zhHans: "选择目的地", ko: "목적지 선택")
    static let chooseStart = L10n("出発地を選択", "Choose start", zhHant: "選擇出發地", zhHans: "选择出发地", ko: "출발지 선택")
    static let originPrompt = L10n("現在地を取得できません。出発地を選んでください。", "Your location is unavailable. Choose where you start.", zhHant: "無法取得目前位置，請選擇出發地。", zhHans: "无法获取当前位置，请选择出发地。", ko: "현재 위치를 가져올 수 없습니다. 출발지를 선택해 주세요.")
    static let destinationPrompt = L10n("現在地を取得できません。目的地を選んでください。", "Your location is unavailable. Choose where you are going.", zhHant: "無法取得目前位置，請選擇目的地。", zhHans: "无法获取当前位置，请选择目的地。", ko: "현재 위치를 가져올 수 없습니다. 목적지를 선택해 주세요.")
    static let routeStaleOverlay = L10n("EV運転状況：未確認", "Elevator status unconfirmed", zhHant: "電梯運作狀態：未確認", zhHans: "电梯运行状态：未确认", ko: "엘리베이터 운행 상태: 미확인")
    static let routeWidthUnverified = L10n("通路幅：未確認", "Path width unconfirmed", zhHant: "通道寬度：未確認", zhHans: "通道宽度：未确认", ko: "통로 폭: 미확인")
    static let noPosition = L10n("現在地を取得できません", "Location unavailable", zhHant: "無法取得目前位置", zhHans: "无法获取当前位置", ko: "현재 위치를 가져올 수 없습니다")
    static let profile = L10n("経路の種類", "Route type", zhHant: "路線類型", zhHans: "路线类型", ko: "경로 유형")
    static let fastest = L10n("最速", "Fastest", zhHant: "最快", zhHans: "最快", ko: "최단 시간")
    static let shortest = L10n("最短", "Shortest", zhHant: "最短距離", zhHans: "最短距离", ko: "최단 거리")
    static let stepFree = L10n("段差なし", "Step-free", zhHant: "無階梯", zhHans: "无台阶", ko: "계단 없음")
    static let preferIndoor = L10n("屋内を優先", "Prefer indoors", zhHant: "優先走室內", zhHans: "优先走室内", ko: "실내 경로 우선")
    static let pickStartOnMapPrompt = L10n("地図で出発地を選択", "Choose start on map", zhHant: "在地圖上選擇出發地", zhHans: "在地图上选择出发地", ko: "지도에서 출발지 선택")
    static let pickDestinationOnMapPrompt = L10n("地図で目的地を選択", "Choose destination on map", zhHant: "在地圖上選擇目的地", zhHans: "在地图上选择目的地", ko: "지도에서 목적지 선택")
    static let confirm = L10n("決定", "Confirm", zhHant: "確定", zhHans: "确定", ko: "확인")
    static let pickedPoint = L10n("地図上の地点", "Picked point", zhHant: "地圖上的地點", zhHans: "地图上的地点", ko: "지도 위 지점")
    static let selectedPoint = L10n("指定した場所", "Selected point", zhHant: "指定地點", zhHans: "指定地点", ko: "선택한 위치")
    static let selectedPointHint = L10n("地図上でタップした地点です。", "A spot you tapped on the map.", zhHant: "您在地圖上點選的地點。", zhHans: "您在地图上点击的地点。", ko: "지도에서 탭한 위치입니다.")
    static let directionsHere = L10n("ここへ案内", "Directions here", zhHant: "導航至此處", zhHans: "导航至此处", ko: "여기로 길안내")
    static let nextFloor = L10n("次のフロアへ", "Next floor", zhHant: "前往下一樓層", zhHans: "前往下一楼层", ko: "다음 층으로")
    static let previousFloor = L10n("前のフロアへ", "Previous floor", zhHant: "返回上一樓層", zhHans: "返回上一楼层", ko: "이전 층으로")
    static let pickOffMapToast = L10n("駅構内の地点に合わせてください", "Move the pin onto the station", zhHant: "請將標記移至車站內區域", zhHans: "请将标记移至车站内区域", ko: "핀을 역 구내로 맞춰 주세요")
    static let sameEndpointsTitle = L10n("出発地と目的地が同じです", "Start and destination are the same", zhHant: "出發地與目的地相同", zhHans: "出发地与目的地相同", ko: "출발지와 목적지가 같습니다")
    static let sameEndpointsBody = L10n("出発地または目的地を変更してください。", "Choose a different start or destination to plan a route.", zhHant: "請變更出發地或目的地以規劃路線。", zhHans: "请更改出发地或目的地以规划路线。", ko: "경로를 탐색하려면 출발지 또는 목적지를 변경해 주세요.")
    static let start = L10n("案内開始", "Start", zhHant: "開始導引", zhHans: "开始导航", ko: "안내 시작")
    static let stepList = L10n("経路の詳細", "Step by step", zhHant: "詳細路線", zhHans: "详细路线", ko: "상세 경로")
    static let noStairs = L10n("階段・エスカレーターなし", "No stairs or escalators", zhHant: "不含樓梯與電扶梯", zhHans: "不含楼梯和自动扶梯", ko: "계단·에스컬레이터 없음")
    static let noRouteTitle = L10n("段差のない経路がありません", "No step-free route", zhHant: "找不到無階梯路線", zhHans: "找不到无台阶路线", ko: "계단 없는 경로가 없습니다")
    static let noRouteBody = L10n("この経路で使えるエレベーターがすべて運転休止中です。階段を使う経路へ自動で切り替えることはありません。", "Every elevator on this journey is out of service. We will never switch you to stairs automatically.", zhHant: "此路線可用的電梯目前全數暫停服務。系統不會自動改為需要走樓梯的路線。", zhHans: "此路线可用的电梯目前全部暂停服务。系统不会自动切换为需要走楼梯的路线。", ko: "이 경로에서 이용할 수 있는 엘리베이터가 모두 운행 중단되었습니다. 계단을 이용하는 경로로 자동 전환되지 않습니다.")
    static let noRouteHelp = L10n("駅係員がお手伝いします", "Station staff can help", zhHant: "站務人員可提供協助", zhHans: "车站工作人员可提供协助", ko: "역무원이 도와드릴 수 있습니다")
    static let noRouteGeneric = L10n("この条件で通れる経路が見つかりません。", "No route satisfies this profile.", zhHant: "找不到符合此條件的可行路線。", zhHans: "找不到符合此条件的可行路线。", ko: "이 조건으로 이동할 수 있는 경로를 찾을 수 없습니다.")
    static let noRouteFoundTitle = L10n("経路が見つかりません", "No route found", zhHant: "找不到路線", zhHans: "找不到路线", ko: "경로를 찾을 수 없습니다")
    static let noRouteFoundBody = L10n("別の地点または施設を選んでやり直してください。", "Choose another point or place and try again.", zhHant: "請選擇其他地點或設施後再試一次。", zhHans: "请选择其他地点或设施后再试一次。", ko: "다른 지점이나 시설을 선택해 다시 시도해 주세요.")
    static let remaining = L10n("残り", "Left", zhHant: "剩餘", zhHans: "剩余", ko: "남은 시간")
    static let nextStep = L10n("次へ", "Next", zhHant: "下一步", zhHans: "下一步", ko: "다음")
    static let prevStep = L10n("前へ", "Back", zhHant: "上一步", zhHans: "上一步", ko: "이전")
    static let end = L10n("終了", "End", zhHant: "結束", zhHans: "结束", ko: "종료")
    static let moveStartPoint = L10n("地図で現在地を移動", "Move starting point", zhHant: "在地圖上移動目前位置", zhHans: "在地图上移动当前位置", ko: "지도에서 현재 위치 이동")
    static let resetStartPoint = L10n("元の位置に戻す", "Reset", zhHant: "重設位置", zhHans: "重置位置", ko: "초기화")
    static let pickTeleportPrompt = L10n("マップ上の施設または通路をタップして現在地を移動", "Tap a facility or spot on the map to move your location", zhHant: "點按地圖上的設施或通道以移動您的位置", zhHans: "点击地图上的设施或通道以移动您的位置", ko: "지도에서 시설이나 통로를 눌러 현재 위치를 이동하세요")
    static let teleportedToast = L10n("現在地を移動しました", "Starting point moved", zhHant: "已移動目前位置", zhHans: "已移动当前位置", ko: "현재 위치가 이동되었습니다")
    static let startPointResetToast = L10n("現在地を元の位置に戻しました", "Starting point reset", zhHant: "已恢復原始位置", zhHans: "已恢复原始位置", ko: "현재 위치가 초기화되었습니다")
    static let demoWalkSimulator = L10n("デモ歩行シミュレーター", "Demo Walk Simulator", zhHant: "模擬步行測試器", zhHans: "模拟步行测试器", ko: "데모 보행 시뮬레이터")
    static let demoWalkHint = L10n("案内中の自動歩行・速度・ルート外れやEV休止を再現します。", "Simulate live walking, speed, off-route rerouting, and elevator outages.", zhHant: "模擬導引中的自動步行、速度、偏離路線重新規劃與電梯暫停服務。", zhHans: "模拟导航中的自动步行、速度、偏离路线重新规划与电梯暂停服务。", ko: "안내 중 자동 보행, 속도, 경로 이탈 재탐색 및 엘리베이터 운행 중단을 시뮬레이션합니다.")
    static let autoDemoWalk = L10n("案内開始時に自動歩行", "Auto-walk on start", zhHant: "開始導引時自動步行", zhHans: "开始导航时自动步行", ko: "안내 시작 시 자동 보행")
    static let demoWalkStartHint = L10n("案内開始後に再生・シーク・再現ツールが使えます。", "Start navigation to use playback, scrubbing, and simulation tools.", zhHant: "開始導引後即可使用播放、拖曳進度與模擬工具。", zhHans: "开始导航后即可使用播放、拖动进度和模拟工具。", ko: "안내를 시작하면 재생, 탐색 및 시뮬레이션 도구를 사용할 수 있습니다.")
    static let pause = L10n("一時停止", "Pause", zhHant: "暫停", zhHans: "暂停", ko: "일시정지")
    static let resume = L10n("再開", "Resume", zhHant: "繼續", zhHans: "继续", ko: "재개")
    static let replay = L10n("もう一度", "Replay", zhHant: "重播", zhHans: "重播", ko: "다시 재생")
    static let walkSpeed = L10n("歩行速度", "Walk speed", zhHant: "步行速度", zhHans: "步行速度", ko: "보행 속도")
    static let overview = L10n("全体", "Overview", zhHant: "總覽", zhHans: "总览", ko: "전체 보기")
    static let headingUp = L10n("進行方向", "Heading-up", zhHant: "前進方向朝上", zhHans: "前进方向朝上", ko: "진행 방향")
    static let northUpShort = L10n("北を上", "North-up", zhHant: "北方朝上", zhHans: "北方朝上", ko: "북쪽 고정")
    static let routeProgress = L10n("経路の進み具合", "Route progress", zhHant: "路線進度", zhHans: "路线进度", ko: "경로 진행률")
    static let recenter = L10n("現在地に戻る", "Re-centre", zhHant: "回到目前位置", zhHans: "回到当前位置", ko: "현재 위치로")
    static let arrived = L10n("到着しました", "You have arrived", zhHant: "已抵達目的地", zhHans: "已到达目的地", ko: "도착했습니다")
    static let arrivedShort = L10n("到着", "Arrived", zhHant: "已抵達", zhHans: "已到达", ko: "도착")
    static let viewDetails = L10n("詳細を見る", "View details", zhHant: "查看詳情", zhHans: "查看详情", ko: "상세 보기")
    static let options = L10n("オプション", "Options", zhHant: "選項", zhHans: "选项", ko: "옵션")
    static let navNow = L10n("すぐ", "Now", zhHant: "立即", zhHans: "立即", ko: "지금")
    static let acceptReroute = L10n("新しい経路へ", "Use new route", zhHant: "採用新路線", zhHans: "使用新路线", ko: "새 경로 사용")
    static let keepRoute = L10n("今の経路を維持", "Keep current", zhHant: "維持目前路線", zhHans: "保持当前路线", ko: "현재 경로 유지")
    static let fareGateChange = L10n("改札通過が変わります", "Changes fare gates", zhHant: "驗票閘門通行方式有變更", zhHans: "检票闸机通行方式有变更", ko: "개찰구 통과 여부가 변경됩니다")
    static let switchToFloor = L10n("に切替", "Switch to", zhHant: "切換至", zhHans: "切换至", ko: "전환:")
    static let rerouteFromFloor = L10n("から再検索", "Reroute from", zhHant: "從此處重新規劃", zhHans: "从此处重新规划", ko: "경로 재탐색:")
    static let takeStairsAlt = L10n("階段・エスカレーターに変更", "Take stairs / escalator", zhHant: "改走樓梯／電扶梯", zhHans: "改走楼梯/自动扶梯", ko: "계단·에스컬레이터로 변경")
    static let fixPosition = L10n("現在地を修正", "Fix position", zhHant: "修正目前位置", zhHans: "修正当前位置", ko: "현재 위치 수정")
    static let confirmArrival = L10n("到着を確定", "Confirm arrival", zhHant: "確認已抵達", zhHans: "确认已到达", ko: "도착 확인")
    static let stepFreeBlockedNav = L10n("エレベーター休止のため段差なし経路へ変更できません", "Step-free route unavailable due to outage", zhHant: "因電梯暫停服務，無法切換至無階梯路線", zhHans: "因电梯暂停服务，无法切换至无台阶路线", ko: "엘리베이터 운행 중단으로 계단 없는 경로로 변경할 수 없습니다")
    static let noRouteTripTitle = L10n("この経路は通行できません", "This route is closed", zhHant: "此路線無法通行", zhHans: "此路线无法通行", ko: "이 경로는 통행할 수 없습니다")
    static let tryRouteAgain = L10n("もう一度探す", "Try again", zhHant: "重新搜尋", zhHans: "重新搜索", ko: "다시 찾기")
    static let doorFront = L10n("前のドアが開きます", "Front doors open", zhHant: "前方車門開啟", zhHans: "前方门开启", ko: "앞쪽 문이 열립니다")
    static let doorRear = L10n("後ろのドアが開きます", "Rear doors open", zhHant: "後方車門開啟", zhHans: "后方门开启", ko: "뒤쪽 문이 열립니다")
    static let doorLeft = L10n("左のドアが開きます", "Left doors open", zhHant: "左側門開啟", zhHans: "左侧门开启", ko: "왼쪽 문이 열립니다")
    static let doorRight = L10n("右のドアが開きます", "Right doors open", zhHant: "右側門開啟", zhHans: "右侧门开启", ko: "오른쪽 문이 열립니다")
    static let blockCurrentConnector = L10n("この設備を避けて迂回", "Blocked? Reroute", zhHant: "無法通行？改道繞行", zhHans: "无法通行？绕行路线", ko: "이용 불가? 우회하기")
    static let expandFloors = L10n("全フロアを表示", "Show all floors", zhHant: "顯示所有樓層", zhHans: "显示全部楼层", ko: "모든 층 표시")
    static let view3d = L10n("3D表示に切り替え", "Switch to 3D", zhHant: "切換至 3D 檢視", zhHans: "切换至 3D 视图", ko: "3D 보기로 전환")
    static let view2d = L10n("2D表示に切り替え", "Switch to 2D", zhHant: "切換至 2D 檢視", zhHans: "切换至 2D 视图", ko: "2D 보기로 전환")
    static let explode = L10n("階層の間隔", "Floor spread", zhHant: "樓層間距", zhHans: "楼层间距", ko: "층 간격")
    static let northUp = L10n("北を上に戻す", "Reset to north", zhHant: "恢復北方朝上", zhHans: "恢复北方朝上", ko: "북쪽 위로 초기화")
    static let locate = L10n("現在地を表示", "Show my location", zhHant: "顯示目前位置", zhHans: "显示当前位置", ko: "현재 위치 표시")
    static let floorLayers = L10n("フロア表示", "Floor display", zhHant: "樓層顯示", zhHans: "楼层显示", ko: "층 표시")
    static let singleFloor = L10n("1フロア", "Single floor", zhHant: "單一樓層", zhHans: "单层显示", ko: "단일 층")
    static let floorsAbove = L10n("上の階", "Floors above", zhHant: "較高樓層", zhHans: "上方楼层", ko: "위층")
    static let floorsBelow = L10n("下の階", "Floors below", zhHant: "較低樓層", zhHans: "下方楼层", ko: "아래층")
    static let allFloorsOpen = L10n("すべての階を表示", "Show all floors", zhHant: "顯示全部樓層", zhHans: "显示所有楼层", ko: "모든 층 보기")
    static let floorsGroupAbove = L10n("上層階", "Upper floors", zhHant: "地上樓層", zhHans: "地上楼层", ko: "지상층")
    static let floorsGroupGround = L10n("1階", "Ground level", zhHant: "地面層", zhHans: "地面层", ko: "1층")
    static let floorsGroupBelow = L10n("地下", "Below ground", zhHant: "地下樓層", zhHans: "地下楼层", ko: "지하층")
    static let onRoute = L10n("経路が通るフロア", "on the route", zhHant: "路線行經的樓層", zhHans: "路线途经的楼层", ko: "경로가 지나는 층")
    static let stackedFloors = L10n("全フロア表示中", "Shown in All floors", zhHant: "正顯示所有樓層", zhHans: "正显示全部楼层", ko: "전체 층 표시 중")
    static let dataPackage = L10n("駅データ", "Station data", zhHant: "車站資料", zhHans: "车站数据", ko: "역 데이터")
    static let synthetic = L10n("合成データ（実在の駅ではありません）", "Synthetic fixture (not a real station)", zhHant: "模擬資料（非真實車站）", zhHans: "模拟数据（非真实车站）", ko: "가상 데이터 (실제 역이 아닙니다)")
    static let loading = L10n("読み込み中…", "Loading…", zhHant: "載入中…", zhHans: "加载中…", ko: "불러오는 중…")
    static let loadFailed = L10n("読み込めませんでした", "Could not load package", zhHant: "無法載入套件", zhHans: "无法加载数据包", ko: "패키지를 불러올 수 없습니다")
    static let floorCountUnit = L10n("フロア", "floors", zhHant: "層樓", zhHans: "层楼", ko: "개 층")
    static let stationMap = L10n("駅構内マップ", "Station map", zhHant: "車站平面圖", zhHans: "车站平面图", ko: "역 구내 지도")
    static let prototypeNote = L10n("ステナビ 試作版 · 表示内容はすべてデモです", "Sta.Navi prototype · all content is demo data", zhHant: "Sta.Navi 原型版 · 顯示內容皆為示範資料", zhHans: "Sta.Navi 原型版 · 显示内容均为演示数据", ko: "Sta.Navi 프로토타입 · 표시된 내용은 모두 데모 데이터입니다")
    static let bundled = L10n("同梱（合成）", "Bundled (synthetic)", zhHant: "內建（模擬）", zhHans: "内置（模拟）", ko: "내장 (가상)")
    static let onDevice = L10n("端末内", "On this device", zhHant: "本機檔案", zhHans: "本地文件", ko: "기기 저장소")
    static let documentsHint = L10n("Finder または「ファイル」アプリで .knznav をこのアプリの書類フォルダに置くと、ここに表示されます。", "Copy a .knznav into this app's Documents folder (Finder or the Files app) and it appears here.", zhHant: "透過 Finder 或「檔案」App 將 .knznav 複製至此 App 的文件資料夾後，即會顯示於此處。", zhHans: "通过访达或“文件”App 将 .knznav 复制到此 App 的文稿文件夹后，即会显示在此处。", ko: "Finder 또는 '파일' 앱으로 .knznav를 이 앱의 문서 폴더에 복사하면 여기에 표시됩니다.")
    static let coreInfo = L10n("コアライブラリ", "Core library", zhHant: "核心函式庫", zhHans: "核心库", ko: "코어 라이브러리")
    static let selected = L10n("選択中", "selected", zhHant: "已選取", zhHans: "已选中", ko: "선택됨")
    static let categoriesHeader = L10n("施設をさがす", "Browse places", zhHant: "瀏覽設施", zhHans: "浏览设施", ko: "시설 찾아보기")
    static let searchResults = L10n("検索結果", "Search results", zhHant: "搜尋結果", zhHans: "搜索结果", ko: "검색 결과")
    static let filterThisFloor = L10n("このフロア", "This floor", zhHant: "此樓層", zhHans: "本楼层", ko: "현재 층")
    static let filterAll = L10n("すべて", "All", zhHant: "全部", zhHans: "全部", ko: "전체")
    static let formatGateOne = L10n("改札通過", "1 ticket gate", zhHant: "經過 1 個驗票閘門", zhHans: "经过 1 个检票闸机", ko: "개찰구 1곳 통과")
    static let rerouteOfferPlain = L10n("新しい経路が利用できます", "New route available", zhHant: "有新的路線可用", zhHans: "有新的路线可用", ko: "새로운 경로를 이용할 수 있습니다")
    static let voiceGuidance = L10n("音声案内", "Voice guidance", zhHant: "語音導航", zhHans: "语音导航", ko: "음성 안내")
    static let voiceOff = L10n("オフ", "Off", zhHant: "關閉", zhHans: "关闭", ko: "끔")
    static let voiceAlerts = L10n("通知のみ", "Alerts", zhHant: "僅提醒", zhHans: "仅提醒", ko: "알림만")
    static let voiceFull = L10n("すべて", "Full", zhHant: "完整", zhHans: "完整", ko: "전체")
    static let voiceAuto = L10n("自動", "Auto", zhHant: "自動", zhHans: "自动", ko: "자동")
    static let speakerMuted = L10n("スピーカー：消音中", "Speaker muted", zhHant: "揚聲器已靜音", zhHans: "扬声器已静音", ko: "스피커 음소거됨")
    static let headphonesAlerts = L10n("ヘッドホン接続中：通知のみ", "Headphones: alerts only", zhHant: "耳機已連接：僅提醒", zhHans: "耳机已连接：仅提醒", ko: "헤드폰 연결됨: 알림만")
    static let haptics = L10n("振動", "Haptics", zhHant: "觸覺回饋", zhHans: "触觉反馈", ko: "햅틱")
    static let prepareHaptics = L10n("事前通知バイブ", "Prepare haptics", zhHant: "預備觸覺回饋", zhHans: "预备触觉反馈", ko: "사전 알림 햅틱")
    static let feelTurnPatterns = L10n("曲がる振動を試す", "Feel turn patterns", zhHant: "體驗轉彎震動", zhHans: "体验转弯震动", ko: "방향 진동 체험")
    static let testTurnLeft = L10n("左折", "Left", zhHant: "左轉", zhHans: "左转", ko: "좌회전")
    static let testTurnRight = L10n("右折", "Right", zhHant: "右轉", zhHans: "右转", ko: "우회전")
    static let fixMyLocation = L10n("現在地を修正する", "Fix my location", zhHant: "修正我的位置", zhHans: "修正我的位置", ko: "내 위치 수정")
    static let fixSheetTitle = L10n("現在地を修正", "Fix location", zhHant: "修正位置", zhHans: "修正位置", ko: "위치 수정")
    static let fixSheetHint = L10n("近くの出口・改札・目印をタップしてください", "Tap a nearby exit, gate, or landmark", zhHant: "請點選附近的出口、閘門或地標", zhHans: "请点选附近的出口、闸机或地标", ko: "근처 출구, 개찰구 또는 랜드마크를 탭하세요")
    static let signCodeLabel = L10n("案内表示コード", "Sign code", zhHant: "指示牌代碼", zhHans: "指示牌代码", ko: "안내 표지 코드")
    static let signCodePlaceholder = L10n("案内コードを入力（例: A3, EV-2）", "Enter sign code (e.g. A3, EV-2)", zhHant: "輸入指示牌代碼（例：A3, EV-2）", zhHans: "输入指示牌代码（例：A3, EV-2）", ko: "표지 코드 입력 (예: A3, EV-2)")
    static let signCodeSubmit = L10n("適用", "Apply", zhHant: "套用", zhHans: "应用", ko: "적용")
    static let signCodeNotFound = L10n("この案内コードは見つかりませんでした", "Sign code not found in this station", zhHant: "在此車站找不到此指示牌代碼", zhHans: "在此车站找不到此指示牌代码", ko: "이 역에서 해당 표지 코드를 찾을 수 없습니다")
    static let paidZone = L10n("改札内", "Inside gates", zhHant: "付費區", zhHans: "付费区", ko: "개찰구 안")
    static let freeZone = L10n("改札外", "Outside gates", zhHant: "非付費區", zhHans: "非付费区", ko: "개찰구 밖")
    static let liveSensors = L10n("ライブセンサー", "Live sensors", zhHant: "即時感測器", zhHans: "实时传感器", ko: "실시간 센서")
    static let tripRecording = L10n("歩行記録", "Trip recording", zhHant: "行程記錄", zhHans: "行程记录", ko: "여행 기록")
    static let tripRecordingHint = L10n("デバッグ用の歩行データを記録します（個人情報は含まれません）", "Record walk data for debugging (no personal data included)", zhHant: "記錄步行資料供除錯使用（不包含個人資料）", zhHans: "记录步行数据供调试使用（不包含个人数据）", ko: "디버깅용 보행 데이터를 기록합니다 (개인 정보 미포함)")
    static let motionPermission = L10n("モーションセンサーを使用して歩数とフロア検出を行います", "Motion sensors are used for step counting and floor detection", zhHant: "使用動作感測器進行步數計算和樓層偵測", zhHans: "使用运动传感器进行步数计算和楼层检测", ko: "동작 센서를 사용하여 걸음 수 계산 및 층 감지를 수행합니다")
    static let locationPermission = L10n("屋外GPSは建物の出入口付近でのみ使用します", "Outdoor GPS is used only near building entrances", zhHant: "室外GPS僅在建築物入口附近使用", zhHans: "室外GPS仅在建筑物入口附近使用", ko: "실외 GPS는 건물 출입구 근처에서만 사용됩니다")
    static let aboutSection = L10n("このアプリについて", "About", zhHant: "關於本應用程式", zhHans: "关于本应用", ko: "앱 정보")
    static let howToUse = L10n("使い方", "How to Use", zhHant: "使用說明", zhHans: "使用说明", ko: "사용 방법")
    static let termsOfUse = L10n("利用規約", "Terms of Use", zhHant: "使用條款", zhHans: "使用条款", ko: "이용약관")
    static let privacyPolicy = L10n("プライバシーポリシー", "Privacy Policy", zhHant: "隱私權政策", zhHans: "隐私政策", ko: "개인정보 처리방침")
    static let contactFeedback = L10n("お問い合わせ・フィードバック", "Contact & Feedback", zhHant: "聯絡與意見回饋", zhHans: "联系与反馈", ko: "문의 및 피드백")
    static let openSourceLicences = L10n("オープンソースライセンス", "Open Source Licences", zhHant: "開放原始碼授權", zhHans: "开源许可", ko: "오픈소스 라이선스")
    static let appVersion = L10n("アプリバージョン", "App version", zhHant: "應用程式版本", zhHans: "应用版本", ko: "앱 버전")
    static let contentVersion = L10n("コンテンツバージョン", "Content version", zhHant: "內容版本", zhHans: "内容版本", ko: "콘텐츠 버전")
    static let contentVersionUnloaded = L10n("未読み込み", "Not loaded", zhHant: "尚未載入", zhHans: "未加载", ko: "로드되지 않음")
    static let machineTranslationTitle = L10n("翻訳について", "Translation notice", zhHant: "翻譯說明", zhHans: "翻译说明", ko: "번역 안내")
    static let machineTranslationNotice = L10n("この言語の表記には機械支援による翻訳が含まれており、現在確認・見直しを進めています。", "Translations for this language are machine-assisted and currently under review.", zhHant: "此語言的介面與資訊包含機器輔助翻譯，目前正進行人工審核與修訂。", zhHans: "此语言的界面与信息包含机器辅助翻译，目前正在进行人工审核与修订。", ko: "이 언어의 번역은 기계 번역을 활용하여 제공되며 현재 검토 및 개선이 진행 중입니다.")
    static let legalPlaceholderBadge = L10n("仮原稿（法務確認前）", "Placeholder · Pending legal review", zhHant: "暫定內容 · 尚待法務審核", zhHans: "占位内容 · 待法务审核", ko: "임시 문서 · 법무 검토 예정")
    static let termsPlaceholderBody = L10n("本画面はオフライン確認用の利用規約プレースホルダーです。正式リリース前に法務確認済みの規約本文へ差し替えられます。\n\n1. 本アプリは駅構内などの屋内移動を支援する案内情報を提供します。実際の標識・係員の指示および周囲の安全を優先してください。\n2. 表示されるフロア情報・設備の稼働状況・所要時間は参考値であり、現場の状況と異なる場合があります。\n3. 規約の最終版・改定手続きおよび準拠法に関する条項は、公開前の法務審査にて確定されます。", "This document is an offline placeholder for the Terms of Use and is pending legal review before public release.\n\n1. This app provides indoor wayfinding guidance for reference only. Always follow physical signage, staff instructions, and prioritize personal safety.\n2. Floor layouts, facility availability, and estimated walking times are indicative and may differ from on-site conditions.\n3. Final legal terms, update procedures, and governing law clauses will replace this placeholder prior to launch.", zhHant: "本文件為離線預覽用之使用條款暫定內容，正式發布前將經法務審核並替換為正式條文。\n\n1. 本應用程式提供室內導引參考資訊，移動時請優先遵循現場標示、工作人員指示並注意周遭安全。\n2. 樓層配置、設施運作狀態與預估步行時間僅供參考，可能與現場實際情況有所差異。\n3. 正式條款、修訂程序與準據法等規定將於上線前完成法務審核後更新。", zhHans: "本文件为离线预览用的使用条款占位内容，正式发布前将经法务审核并替换为正式条文。\n\n1. 本应用提供室内导航参考信息，通行时请优先遵循现场标识、工作人员指示并注意周围安全。\n2. 楼层布局、设施运行状态与预估步行时间仅供参考，可能与现场实际情况存在差异。\n3. 正式条款、修订流程及适用法律等规定将在上线前完成法务审核后更新。", ko: "이 문서는 오프라인 확인용 이용약관 임시 본문이며, 정식 출시 전 법무 검토를 거쳐 확정본으로 교체됩니다.\n\n1. 본 앱은 실내 길안내 참고 정보를 제공합니다. 이동 시에는 항상 현장 표지판과 안내 직원의 지시 및 주변 안전을 우선해 주세요.\n2. 층별 안내, 시설 운행 상태, 예상 소요 시간은 참고용이며 실제 현장 상황과 다를 수 있습니다.\n3. 최종 약관, 개정 절차 및 준거법 조항은 출시 전 법무 검토를 통해 확정됩니다.")
    static let privacyPlaceholderBody = L10n("本画面はオフライン確認用のプライバシーポリシープレースホルダーです。正式リリース前に法務確認済みの本文へ差し替えられます。\n\n1. 端末内処理：ルート検索・現在地推定・設定の保存は原則として端末内（オフライン）で完結します。\n2. センサー利用：歩数・気圧・位置情報センサーは屋内測位機能の補助にのみ使用され、明示的な操作なしに外部へ送信されません。\n3. データ取り扱いおよびお問い合わせ窓口の詳細は、公開前の法務審査にて確定されます。", "This document is an offline placeholder for the Privacy Policy and is pending legal review before public release.\n\n1. On-device processing: Route planning, indoor positioning, and preferences such as language and consent state are stored locally on your device.\n2. Sensor usage: Motion, barometric, and location sensors are used solely to assist indoor positioning and are not transmitted externally without explicit action.\n3. Final data-handling disclosures and privacy contact details will replace this placeholder prior to launch.", zhHant: "本文件為離線預覽用之隱私權政策暫定內容，正式發布前將經法務審核並替換為正式條文。\n\n1. 裝置端處理：路線規劃、室內定位與語言、同意狀態等偏好設定皆於裝置本機離線處理與保存。\n2. 感測器使用：動作、氣壓與定位感測器僅用於輔助室內定位，未經明確操作不會對外傳送。\n3. 正式資料處理說明與隱私聯絡資訊將於上線前完成法務審核後更新。", zhHans: "本文件为离线预览用的隐私政策占位内容，正式发布前将经法务审核并替换为正式条文。\n\n1. 设备端处理：路线规划、室内定位以及语言和同意状态等偏好设置均在设备本地离线处理和保存。\n2. 传感器使用：运动、气压和定位传感器仅用于辅助室内定位，未经明确操作不会向外传输。\n3. 正式数据处理说明及隐私联系信息将在上线前完成法务审核后更新。", ko: "이 문서는 오프라인 확인용 개인정보 처리방침 임시 본문이며, 정식 출시 전 법무 검토를 거쳐 확정본으로 교체됩니다.\n\n1. 기기 내 처리: 경로 탐색, 실내 위치 추정 및 언어·동의 설정은 기본적으로 기기 내부에서 오프라인으로 처리·저장됩니다.\n2. 센서 사용: 모션, 기압 및 위치 센서는 실내 측위 보조 목적에만 사용되며 명시적 동작 없이 외부로 전송되지 않습니다.\n3. 최종 개인정보 처리 항목 및 문의처 안내는 출시 전 법무 검토를 통해 확정됩니다.")
    static let contactPlaceholderBody = L10n("お問い合わせ・フィードバック窓口の案内（プレースホルダー）\n\n正式リリース時には、サポートフォームおよび不具合報告窓口がこちらに表示されます。\n\n現在この画面はオフラインで動作しており、入力内容や端末情報の外部送信は行われません。ご意見・改善提案はプロジェクトのテスト担当窓口まで共有してください。", "Support & feedback information (placeholder)\n\nBefore public release, the official support channel and issue-reporting details will be listed here.\n\nThis screen works completely offline and does not transmit any personal or device data. Please share feedback through the project's designated testing channel.", zhHant: "支援與意見回饋說明（暫定內容）\n\n正式發布前，官方支援管道與問題回報方式將顯示於此處。\n\n本畫面完全離線運作，不會傳送任何個人或裝置資料。歡迎透過專案指定的測試管道提供意見與建議。", zhHans: "支持与反馈说明（占位内容）\n\n正式发布前，官方支持渠道与问题反馈方式将显示在此处。\n\n本页面完全离线运行，不会传输任何个人或设备数据。请通过项目指定的测试渠道提交您的意见与建议。", ko: "문의 및 피드백 안내 (임시 문서)\n\n정식 출시 전 공식 지원 채널 및 오류 제보 안내가 이곳에 표시됩니다.\n\n이 화면은 완전히 오프라인으로 동작하며 개인정보나 기기 정보를 외부로 전송하지 않습니다. 의견은 프로젝트의 지정된 테스트 채널로 전달해 주세요.")
    static let licencesIntro = L10n("本アプリは以下のデータ、オープンソースソフトウェアおよびフォントを使用しています。", "This application uses the following data, open-source software and fonts.", zhHant: "本應用程式使用以下資料、開放原始碼軟體與字型。", zhHans: "本应用使用以下数据、开源软件与字体。", ko: "본 앱은 다음 데이터, 오픈소스 소프트웨어 및 글꼴을 사용합니다.")
    static let consentTitle = L10n("ご利用にあたって", "Before You Start", zhHant: "開始使用前", zhHans: "开始使用前", ko: "시작하기 전에")
    static let consentBody = L10n("利用規約とプライバシーポリシーをご確認のうえ、同意してご利用を開始してください。駅構内では実際の標識と周囲の安全を優先してください。", "Please review the Terms of Use and Privacy Policy before continuing. Always follow physical station signage and prioritize safety while walking.", zhHant: "繼續前請先審閱使用條款與隱私權政策。步行時請優先遵循現場標示並注意安全。", zhHans: "继续前请先阅读使用条款与隐私政策。步行时请优先遵循现场标识并注意安全。", ko: "계속하기 전에 이용약관과 개인정보 처리방침을 확인해 주세요. 이동 시에는 항상 현장 표지판과 안전을 우선해 주세요.")
    static let agreeAndContinue = L10n("同意して続ける", "Agree & Continue", zhHant: "同意並繼續", zhHans: "同意并继续", ko: "동의하고 계속하기")
    static let tutorialTitle = L10n("ステナビの使い方", "How to Use Sta.Navi", zhHant: "Sta.Navi 使用指南", zhHans: "Sta.Navi 使用指南", ko: "Sta.Navi 사용 안내")
    static let tutorialSkip = L10n("スキップ", "Skip", zhHant: "略過", zhHans: "跳过", ko: "건너뛰기")
    static let tutorialGetStarted = L10n("はじめる", "Get Started", zhHant: "開始使用", zhHans: "开始使用", ko: "시작하기")
    static let tutorialPlaceholderCaption = L10n("イラスト（仮）", "Placeholder illustration", zhHant: "暫定示意圖", zhHans: "占位示意图", ko: "임시 일러스트")
    static let tutorialCard1Title = L10n("2D・3Dマップとフロア切替", "Indoor 3D/2D Map & Floors", zhHant: "室內 3D/2D 地圖與切換樓層", zhHans: "室内 3D/2D 地图与楼层切换", ko: "실내 3D/2D 지도 및 층 전환")
    static let tutorialCard1Body = L10n("右側のフロアバーで階を切り替え、2D平面図と3D立体表示をワンタップで切り替えられます。", "Switch floors with the floor rail and toggle between a clear 2D plan and an oblique 3D view with one tap.", zhHant: "使用右側樓層列快速切換樓層，並可一鍵切換 2D 平面圖與 3D 立體檢視。", zhHans: "使用右侧楼层栏快速切换楼层，并可一键切换 2D 平面图与 3D 立体视图。", ko: "오른쪽 층 선택 바로 층을 전환하고 한 번의 탭으로 2D 평면도와 3D 입체 보기를 오갈 수 있습니다.")
    static let tutorialCard2Title = L10n("段差なし・最短ルート検索", "Step-Free & Fastest Routing", zhHant: "無階梯與最快路線規劃", zhHans: "无台阶与最快路线规划", ko: "계단 없음 및 최단 경로 탐색")
    static let tutorialCard2Body = L10n("最短・最速ルートに加え、エレベーター優先の段差なしルートを比べて選べます。", "Compare fastest, shortest, and elevator-based step-free routes before you start walking.", zhHant: "出發前可比較最快、最短以及優先使用電梯的無階梯路線。", zhHans: "出发前可比较最快、最短以及优先使用电梯的无台阶路线。", ko: "출발 전에 최단·최속 경로와 엘리베이터 우선 계단 없는 경로를 비교해 선택할 수 있습니다.")
    static let tutorialCard3Title = L10n("ターンバイターン案内と階層移動", "Turn-by-Turn & Floor Transitions", zhHant: "逐向導引與跨樓層移動", zhHans: "逐向导航与跨楼层通行", ko: "턴바이턴 안내 및 층간 이동")
    static let tutorialCard3Body = L10n("曲がり角や改札、エレベーター・エスカレーターでの階層移動を分かりやすく案内します。", "Follow clear step-by-step guidance across turns, ticket gates, elevators, and escalators.", zhHant: "清楚引導每個轉彎、驗票閘門，以及電梯與電扶梯的跨樓層移動。", zhHans: "清晰引导每个转弯、检票闸机，以及电梯与扶梯的跨楼层通行。", ko: "회전 지점, 개찰구, 엘리베이터 및 에스컬레이터 층간 이동을 단계별로 명확하게 안내합니다.")
    static let tutorialCard4Title = L10n("現在地表示と「現在地を修正」", "Live Position & Fix My Position", zhHant: "即時定位與手動修正位置", zhHans: "实时定位与手动修正位置", ko: "실시간 위치 및 내 위치 수정")
    static let tutorialCard4Body = L10n("屋内測位で現在地を追跡します。ずれを感じたときは「現在地を修正」から近くの目印や地図上のピンで補正できます。", "Track your location indoors and use \"Fix my position\" anytime to snap to a nearby landmark or drop a manual pin on the map.", zhHant: "在室內即時追蹤您的位置；若定位偏移，可隨時透過「修正目前位置」選擇附近地標或在地圖上手動標記。", zhHans: "在室内实时追踪您的位置；若定位偏移，可随时通过“修正当前位置”选择附近地标或在地图上手动标记。", ko: "실내에서 현재 위치를 추적하며, 위치가 어긋날 때는 언제든 '내 위치 수정'에서 가까운 랜드마크나 지도 핀으로 보정할 수 있습니다.")
    static let developerSection = L10n("開発者", "Developer", zhHant: "開發人員", zhHans: "开发者", ko: "개발자")
    static let developerDebugOnlyHint = L10n("デバッグビルド専用ツール（リリースビルドでは非表示）", "Debug builds only · hidden in release builds", zhHant: "僅限除錯建置 · 正式版本不顯示", zhHans: "仅限调试构建 · 正式版本不显示", ko: "디버그 빌드 전용 · 릴리스 빌드에서는 숨겨집니다")
    static let q8UnreviewedInspector = L10n("未確認翻訳キー（Q8）", "Unreviewed translations (Q8)", zhHant: "未審核翻譯鍵值（Q8）", zhHans: "未审核翻译键值（Q8）", ko: "미검토 번역 키 (Q8)")
    static let q8AllReviewed = L10n("この言語に未確認キーはありません", "No unreviewed keys for this language", zhHant: "此語言沒有未審核的鍵值", zhHans: "此语言没有未审核的键值", ko: "이 언어에는 미검토 키가 없습니다")
    static let dialogOk = L10n("OK", "OK", zhHant: "確定", zhHans: "确定", ko: "확인")
    static let noPositionBody = L10n("現在地が設定されていません。近くの改札や目印から位置を設定できます。", "Your current location is not set yet. Pick a nearby gate or landmark to set where you are.", zhHant: "尚未設定目前位置，請從附近的閘門或地標選擇您所在的位置。", zhHans: "尚未设置当前位置，请从附近的闸机或地标选择您所在的位置。", ko: "현재 위치가 아직 설정되지 않았습니다. 가까운 개찰구나 랜드마크에서 위치를 지정할 수 있습니다.")
    static let pickWhereIAm = L10n("現在地を選ぶ", "Pick where I am", zhHant: "選擇目前位置", zhHans: "选择当前位置", ko: "현재 위치 선택")
    static let positionUpdatedToast = L10n("現在地を更新しました", "Position updated", zhHant: "已更新目前位置", zhHans: "已更新当前位置", ko: "현재 위치가 업데이트되었습니다")
    static let zoneConfirmedToast = L10n("改札エリアを確認しました", "Zone confirmed", zhHant: "已確認閘門區域", zhHans: "已确认闸机区域", ko: "개찰구 구역이 확인되었습니다")
    static let zoneAmbiguousPrompt = L10n("改札内・改札外のどちらにいますか？", "Inside or outside the gates?", zhHant: "您在閘門內還是閘門外？", zhHans: "您在闸机内还是闸机外？", ko: "개찰구 안과 밖 중 어디에 계신가요?")
    static let zoneAmbiguousBody = L10n("現在地が改札付近のため、エリアを選択すると経路案内が正確になります。", "Your position is near the fare gates. Confirm which side you are on for accurate routing.", zhHant: "目前位置靠近閘門，確認所在區域可提供更準確的路線導引。", zhHans: "当前位置靠近闸机，确认所在区域可提供更准确的路线引导。", ko: "현재 위치가 개찰구 부근입니다. 정확한 길안내를 위해 구역을 선택해 주세요.")
    static let positionApproximate = L10n("おおよその位置", "Approximate", zhHant: "大約位置", zhHans: "大约位置", ko: "대략적 위치")
    static let positionAmbiguous = L10n("要確認", "Ambiguous", zhHant: "待確認", zhHans: "待确认", ko: "확인 필요")
    static let loadingStation = L10n("駅データを読み込み中…", "Loading station…", zhHant: "正在載入車站資料…", zhHans: "正在加载车站数据…", ko: "역 데이터를 불러오는 중…")
    static let clearPosition = L10n("現在地をクリア（未測位）", "Clear location (no position)", zhHant: "清除目前位置（無定位）", zhHans: "清除当前位置（无定位）", ko: "현재 위치 지우기 (위치 없음)")
    static let clearPositionConfirm = L10n("現在地をクリアしますか？徒歩時間の表示が非表示になり、出発地の選択が必要になります。", "Clear your current location? Walking times will be hidden and routes will ask for a starting point.", zhHant: "確定要清除目前位置嗎？清除後將隱藏步行時間，規劃路線時需手動選擇出發地。", zhHans: "确定要清除当前位置吗？清除后将隐藏步行时间，规划路线时需手动选择出发地。", ko: "현재 위치를 지우시겠습니까? 도보 시간이 숨겨지며 경로 탐색 시 출발지를 직접 선택해야 합니다.")
    static let showDemoControls = L10n("デモ操作を表示", "Show demo controls", zhHant: "顯示模擬控制", zhHans: "显示模拟控制", ko: "데모 컨트롤 표시")
    static let routeEnded = L10n("案内を終了しました", "Route ended", zhHant: "已結束導航", zhHans: "已结束导航", ko: "안내가 종료되었습니다")
    static let sensorPermissionDenied = L10n("位置情報または身体活動の許可が必要です", "Location or motion permission is required for live sensors", zhHant: "啟用即時感測器需要位置或活動權限", zhHans: "启用实时传感器需要位置或活动权限", ko: "실시간 센서를 사용하려면 위치 또는 동작 권한이 필요합니다")
    static let openSettings = L10n("設定を開く", "Open Settings", zhHant: "開啟設定", zhHans: "打开设置", ko: "설정 열기")
    static let reducedAccuracyHint = L10n("おおよその位置情報のため、出入口付近の現在地補正の精度が低下します。設定で正確な位置情報をオンにしてください。", "Approximate location is active — entrance snapping will be coarse. Enable Precise Location in Settings.", zhHant: "目前為大約位置，出入口附近定位精準度會降低，請在設定中開啟精準位置。", zhHans: "当前为大致位置，出入口附近定位精度会降低，请在设置中开启精确位置。", ko: "대략적인 위치가 활성화되어 출입구 근처 위치 보정이 부정확할 수 있습니다. 설정에서 정확한 위치를 켜세요.")
    static let fieldDiagnosticsSection = L10n("フィールド診断", "Field Diagnostics", zhHant: "現場診斷", zhHans: "现场诊断", ko: "현장 진단")
    static let recordFieldTrace = L10n("フィールドトレースを記録", "Record field trace", zhHant: "記錄現場軌跡", zhHans: "记录现场轨迹", ko: "현장 트레이스 기록")
    static let exportLastTrace = L10n("直近のトレースを共有", "Export last trace", zhHant: "匯出最近一次軌跡", zhHans: "导出最近一次轨迹", ko: "최근 트레이스 내보내기")
    static let fieldTraceHint = L10n("歩行検証用にセンサー値と位置スナップショットを端末内のみに JSONL 形式で保存します。", "Records sensors, position snapshots, and checkpoints locally on-device as JSONL for walk analysis.", zhHant: "僅在本機以 JSONL 格式記錄感測器、位置快照與標記點，供步行分析使用。", zhHans: "仅在本地以 JSONL 格式记录传感器、位置快照与标记点，供步行分析使用。", ko: "보행 분석을 위해 센서, 위치 스냅샷, 체크포인트를 기기 내부에만 JSONL 형식으로 기록합니다.")
    static let fieldToolsUnlockedToast = L10n("フィールド診断を有効にしました", "Field Diagnostics unlocked", zhHant: "已啟用現場診斷", zhHans: "已启用现场诊断", ko: "현장 진단이 활성화되었습니다")
    static let fieldTraceMark = L10n("記録点", "Mark", zhHant: "標記", zhHans: "标记", ko: "마크")
    static let fieldTraceStop = L10n("トレース記録を停止", "Stop recording", zhHant: "停止記錄", zhHans: "停止记录", ko: "기록 중지")
    static let fieldTraceRecordingLabel = L10n("フィールドトレース記録中", "Recording field trace", zhHant: "正在記錄現場軌跡", zhHans: "正在记录现场轨迹", ko: "현장 트레이스 기록 중")

    static func showInsideGates(_ count: Int) -> L10n { L10n("改札内の\(count)件を表示", "Show \(count) inside the gates", zhHant: "顯示閘門內的 \(count) 個地點", zhHans: "显示闸机内的 \(count) 个地点", ko: "개찰구 안 \(count)곳 표시") }
    static func showOutsideGates(_ count: Int) -> L10n { L10n("改札外の\(count)件を表示", "Show \(count) outside the gates", zhHant: "顯示閘門外的 \(count) 個地點", zhHans: "显示闸机外的 \(count) 个地点", ko: "개찰구 밖 \(count)곳 표시") }
    static func showOtherFloors(_ count: Int) -> L10n { L10n("ほかの階の\(count)件を表示", "Show \(count) on other floors", zhHant: "顯示其他樓層的 \(count) 個地點", zhHans: "显示其他楼层的 \(count) 个地点", ko: "다른 층 \(count)곳 표시") }
    static func explodeLimited(_ n: Int, _ k: String) -> L10n { L10n("\(n)フロアは\(k)倍まで", "Up to \(k)× for \(n) floors", zhHant: "\(n) 個樓層最多展開 \(k)×", zhHans: "\(n) 个楼层最多展开 \(k)×", ko: "\(n)개 층은 최대 \(k)×") }
    static func floorsGap(_ a: String, _ b: String) -> L10n { L10n("\(a)〜\(b)の間の階なし", "No floors between \(a) and \(b)", zhHant: "\(a) 與 \(b) 之間無其他樓層", zhHans: "\(a) 与 \(b) 之间无其他楼层", ko: "\(a)과(와) \(b) 사이에 층 없음") }
    static func walkMinutes(_ minutes: Int) -> L10n { L10n("徒歩\(minutes)分", "\(minutes) min", zhHant: "步行 \(minutes) 分鐘", zhHans: "步行 \(minutes) 分钟", ko: "도보 \(minutes)분") }
    static func resultCountOne(_ count: Int) -> L10n { L10n("\(count)件", "\(count) place", zhHant: "\(count) 個地點", zhHans: "\(count) 个地点", ko: "\(count)곳") }
    static func resultCountOther(_ count: Int) -> L10n { L10n("\(count)件", "\(count) places", zhHant: "\(count) 個地點", zhHans: "\(count) 个地点", ko: "\(count)곳") }
    static func formatMinutes(_ m: Int) -> L10n { L10n("\(m)分", "\(m) min", zhHant: "\(m) 分鐘", zhHans: "\(m) 分钟", ko: "\(m)분") }
    static func formatRemaining(_ time: String) -> L10n { L10n("残り \(time)", "\(time)", zhHant: "剩餘 \(time)", zhHans: "剩余 \(time)", ko: "남은 시간 \(time)") }
    static func formatArrival(_ hhmm: String) -> L10n { L10n("\(hhmm) 着", "arrive \(hhmm)", zhHant: "\(hhmm) 抵達", zhHans: "\(hhmm) 到达", ko: "\(hhmm) 도착") }
    static func formatGateMany(_ count: Int) -> L10n { L10n("改札 \(count)か所", "\(count) ticket gates", zhHant: "經過 \(count) 個驗票閘門", zhHans: "经过 \(count) 个检票闸机", ko: "개찰구 \(count)곳 통과") }
    static func rerouteOfferDelta(_ sign: String, _ mins: Int) -> L10n { L10n("別ルートがあります (\(sign)\(mins)分)", "New route available (\(sign)\(mins) min)", zhHant: "有替代路線（\(sign)\(mins) 分鐘）", zhHans: "有替代路线（\(sign)\(mins) 分钟）", ko: "다른 경로 있음 (\(sign)\(mins)분)") }
    static func wrongFloorHeadline(_ observed: String, _ expected: String) -> L10n { L10n("現在 \(observed) のようです（経路は \(expected)）", "On \(observed) · route continues on \(expected)", zhHant: "目前似乎位於 \(observed)（路線在 \(expected)）", zhHans: "当前似乎位于 \(observed)（路线在 \(expected)）", ko: "현재 \(observed)에 있는 것 같습니다 (경로는 \(expected))") }
    static func switchToFloorLabel(_ floor: String) -> L10n { L10n("\(floor)に切替", "Switch to \(floor)", zhHant: "切換至 \(floor)", zhHans: "切换至 \(floor)", ko: "\(floor)(으)로 전환") }
    static func rerouteFromFloorLabel(_ floor: String) -> L10n { L10n("\(floor)から再検索", "Reroute from \(floor)", zhHant: "從 \(floor) 重新規劃", zhHans: "从 \(floor) 重新规划", ko: "\(floor)에서 경로 재탐색") }
    static func elevatorWaitPrompt(_ seconds: Int) -> L10n { L10n("エレベーター待ち \(seconds)秒", "Waiting for elevator (\(seconds)s)", zhHant: "等候電梯已 \(seconds) 秒", zhHans: "等候电梯已 \(seconds) 秒", ko: "엘리베이터 대기 \(seconds)초") }
    static func wrongStopBadge(_ observed: String, _ target: String) -> L10n { L10n("\(observed)（途中階）· \(target)まで乗ったまま", "This is \(observed) · stay on for \(target)", zhHant: "目前為 \(observed)（中途樓層）· 請續搭至 \(target)", zhHans: "当前为 \(observed)（中途楼层）· 请继续乘坐至 \(target)", ko: "\(observed)(중간층) · \(target)까지 계속 탑승") }
    static func arrivedOnFloor(_ floor: String) -> L10n { L10n("\(floor)に到着", "Arrived on \(floor)", zhHant: "已抵達\(floor)", zhHans: "已到达\(floor)", ko: "\(floor)에 도착") }
    static func contentVersionFormat(_ schema: String, _ gen: Int) -> L10n { L10n("スキーマ \(schema) · 世代 \(gen)", "Schema \(schema) · Gen \(gen)", zhHant: "結構版本 \(schema) · 世代 \(gen)", zhHans: "结构版本 \(schema) · 世代 \(gen)", ko: "스키마 \(schema) · 세대 \(gen)") }
    static func q8UnreviewedCount(_ count: Int) -> L10n { L10n("\(count) 件の未確認キー", "\(count) unreviewed keys", zhHant: "\(count) 個未審核鍵值", zhHans: "\(count) 个未审核键值", ko: "미검토 키 \(count)개") }

    static func resultCount(_ count: Int, _ lang: Lang) -> String {
        (count == 1 ? resultCountOne(count) : resultCountOther(count)).get(lang)
    }

    /// All static keys of `Str`, for the completeness and parity tests.
    static let allStrings: [(String, L10n)] = [
        ("appName", appName),
        ("journeyScheduled", journeyScheduled),
        ("journeyTimes", journeyTimes),
        ("journeyCheckClock", journeyCheckClock),
        ("toeiCredit", toeiCredit),
        ("mlitRailCredit", mlitRailCredit),
        ("searchPlaceholder", searchPlaceholder),
        ("back", back),
        ("cancel", cancel),
        ("close", close),
        ("menu", menu),
        ("language", language),
        ("switchLang", switchLang),
        ("here", here),
        ("youAreHere", youAreHere),
        ("filterPaid", filterPaid),
        ("filterFree", filterFree),
        ("min", min),
        ("lessThanMin", lessThanMin),
        ("floor", floor),
        ("floors", floors),
        ("allFloors", allFloors),
        ("noResults", noResults),
        ("noResultsHint", noResultsHint),
        ("noMatchFilters", noMatchFilters),
        ("resetFilters", resetFilters),
        ("sameSideOfGates", sameSideOfGates),
        ("filterAccessible", filterAccessible),
        ("pickOnMap", pickOnMap),
        ("undo", undo),
        ("done", done),
        ("outsideStationNote", outsideStationNote),
        ("route", route),
        ("go", go),
        ("goHere", goHere),
        ("startHere", startHere),
        ("stepFreeAccess", stepFreeAccess),
        ("from", from),
        ("to", to),
        ("swapEndpoints", swapEndpoints),
        ("chooseDestination", chooseDestination),
        ("chooseStart", chooseStart),
        ("originPrompt", originPrompt),
        ("destinationPrompt", destinationPrompt),
        ("routeStaleOverlay", routeStaleOverlay),
        ("routeWidthUnverified", routeWidthUnverified),
        ("noPosition", noPosition),
        ("profile", profile),
        ("fastest", fastest),
        ("shortest", shortest),
        ("stepFree", stepFree),
        ("preferIndoor", preferIndoor),
        ("pickStartOnMapPrompt", pickStartOnMapPrompt),
        ("pickDestinationOnMapPrompt", pickDestinationOnMapPrompt),
        ("confirm", confirm),
        ("pickedPoint", pickedPoint),
        ("selectedPoint", selectedPoint),
        ("selectedPointHint", selectedPointHint),
        ("directionsHere", directionsHere),
        ("nextFloor", nextFloor),
        ("previousFloor", previousFloor),
        ("pickOffMapToast", pickOffMapToast),
        ("sameEndpointsTitle", sameEndpointsTitle),
        ("sameEndpointsBody", sameEndpointsBody),
        ("start", start),
        ("stepList", stepList),
        ("noStairs", noStairs),
        ("noRouteTitle", noRouteTitle),
        ("noRouteBody", noRouteBody),
        ("noRouteHelp", noRouteHelp),
        ("noRouteGeneric", noRouteGeneric),
        ("noRouteFoundTitle", noRouteFoundTitle),
        ("noRouteFoundBody", noRouteFoundBody),
        ("remaining", remaining),
        ("nextStep", nextStep),
        ("prevStep", prevStep),
        ("end", end),
        ("moveStartPoint", moveStartPoint),
        ("resetStartPoint", resetStartPoint),
        ("pickTeleportPrompt", pickTeleportPrompt),
        ("teleportedToast", teleportedToast),
        ("startPointResetToast", startPointResetToast),
        ("demoWalkSimulator", demoWalkSimulator),
        ("demoWalkHint", demoWalkHint),
        ("autoDemoWalk", autoDemoWalk),
        ("demoWalkStartHint", demoWalkStartHint),
        ("pause", pause),
        ("resume", resume),
        ("replay", replay),
        ("walkSpeed", walkSpeed),
        ("overview", overview),
        ("headingUp", headingUp),
        ("northUpShort", northUpShort),
        ("routeProgress", routeProgress),
        ("recenter", recenter),
        ("arrived", arrived),
        ("arrivedShort", arrivedShort),
        ("viewDetails", viewDetails),
        ("options", options),
        ("navNow", navNow),
        ("acceptReroute", acceptReroute),
        ("keepRoute", keepRoute),
        ("fareGateChange", fareGateChange),
        ("switchToFloor", switchToFloor),
        ("rerouteFromFloor", rerouteFromFloor),
        ("takeStairsAlt", takeStairsAlt),
        ("fixPosition", fixPosition),
        ("confirmArrival", confirmArrival),
        ("stepFreeBlockedNav", stepFreeBlockedNav),
        ("noRouteTripTitle", noRouteTripTitle),
        ("tryRouteAgain", tryRouteAgain),
        ("doorFront", doorFront),
        ("doorRear", doorRear),
        ("doorLeft", doorLeft),
        ("doorRight", doorRight),
        ("blockCurrentConnector", blockCurrentConnector),
        ("expandFloors", expandFloors),
        ("view3d", view3d),
        ("view2d", view2d),
        ("explode", explode),
        ("northUp", northUp),
        ("locate", locate),
        ("floorLayers", floorLayers),
        ("singleFloor", singleFloor),
        ("floorsAbove", floorsAbove),
        ("floorsBelow", floorsBelow),
        ("allFloorsOpen", allFloorsOpen),
        ("floorsGroupAbove", floorsGroupAbove),
        ("floorsGroupGround", floorsGroupGround),
        ("floorsGroupBelow", floorsGroupBelow),
        ("onRoute", onRoute),
        ("stackedFloors", stackedFloors),
        ("dataPackage", dataPackage),
        ("synthetic", synthetic),
        ("loading", loading),
        ("loadFailed", loadFailed),
        ("floorCountUnit", floorCountUnit),
        ("stationMap", stationMap),
        ("prototypeNote", prototypeNote),
        ("bundled", bundled),
        ("onDevice", onDevice),
        ("documentsHint", documentsHint),
        ("coreInfo", coreInfo),
        ("selected", selected),
        ("categoriesHeader", categoriesHeader),
        ("searchResults", searchResults),
        ("filterThisFloor", filterThisFloor),
        ("filterAll", filterAll),
        ("formatGateOne", formatGateOne),
        ("rerouteOfferPlain", rerouteOfferPlain),
        ("voiceGuidance", voiceGuidance),
        ("voiceOff", voiceOff),
        ("voiceAlerts", voiceAlerts),
        ("voiceFull", voiceFull),
        ("voiceAuto", voiceAuto),
        ("speakerMuted", speakerMuted),
        ("headphonesAlerts", headphonesAlerts),
        ("haptics", haptics),
        ("prepareHaptics", prepareHaptics),
        ("feelTurnPatterns", feelTurnPatterns),
        ("testTurnLeft", testTurnLeft),
        ("testTurnRight", testTurnRight),
        ("fixMyLocation", fixMyLocation),
        ("fixSheetTitle", fixSheetTitle),
        ("fixSheetHint", fixSheetHint),
        ("signCodeLabel", signCodeLabel),
        ("signCodePlaceholder", signCodePlaceholder),
        ("signCodeSubmit", signCodeSubmit),
        ("signCodeNotFound", signCodeNotFound),
        ("paidZone", paidZone),
        ("freeZone", freeZone),
        ("liveSensors", liveSensors),
        ("tripRecording", tripRecording),
        ("tripRecordingHint", tripRecordingHint),
        ("motionPermission", motionPermission),
        ("locationPermission", locationPermission),
        ("aboutSection", aboutSection),
        ("howToUse", howToUse),
        ("termsOfUse", termsOfUse),
        ("privacyPolicy", privacyPolicy),
        ("contactFeedback", contactFeedback),
        ("openSourceLicences", openSourceLicences),
        ("appVersion", appVersion),
        ("contentVersion", contentVersion),
        ("contentVersionUnloaded", contentVersionUnloaded),
        ("machineTranslationTitle", machineTranslationTitle),
        ("machineTranslationNotice", machineTranslationNotice),
        ("legalPlaceholderBadge", legalPlaceholderBadge),
        ("termsPlaceholderBody", termsPlaceholderBody),
        ("privacyPlaceholderBody", privacyPlaceholderBody),
        ("contactPlaceholderBody", contactPlaceholderBody),
        ("licencesIntro", licencesIntro),
        ("consentTitle", consentTitle),
        ("consentBody", consentBody),
        ("agreeAndContinue", agreeAndContinue),
        ("tutorialTitle", tutorialTitle),
        ("tutorialSkip", tutorialSkip),
        ("tutorialGetStarted", tutorialGetStarted),
        ("tutorialPlaceholderCaption", tutorialPlaceholderCaption),
        ("tutorialCard1Title", tutorialCard1Title),
        ("tutorialCard1Body", tutorialCard1Body),
        ("tutorialCard2Title", tutorialCard2Title),
        ("tutorialCard2Body", tutorialCard2Body),
        ("tutorialCard3Title", tutorialCard3Title),
        ("tutorialCard3Body", tutorialCard3Body),
        ("tutorialCard4Title", tutorialCard4Title),
        ("tutorialCard4Body", tutorialCard4Body),
        ("developerSection", developerSection),
        ("developerDebugOnlyHint", developerDebugOnlyHint),
        ("q8UnreviewedInspector", q8UnreviewedInspector),
        ("q8AllReviewed", q8AllReviewed),
        ("dialogOk", dialogOk),
        ("noPositionBody", noPositionBody),
        ("pickWhereIAm", pickWhereIAm),
        ("positionUpdatedToast", positionUpdatedToast),
        ("zoneConfirmedToast", zoneConfirmedToast),
        ("zoneAmbiguousPrompt", zoneAmbiguousPrompt),
        ("zoneAmbiguousBody", zoneAmbiguousBody),
        ("positionApproximate", positionApproximate),
        ("positionAmbiguous", positionAmbiguous),
        ("loadingStation", loadingStation),
        ("clearPosition", clearPosition),
        ("clearPositionConfirm", clearPositionConfirm),
        ("showDemoControls", showDemoControls),
        ("routeEnded", routeEnded),
        ("sensorPermissionDenied", sensorPermissionDenied),
        ("openSettings", openSettings),
        ("reducedAccuracyHint", reducedAccuracyHint),
        ("fieldDiagnosticsSection", fieldDiagnosticsSection),
        ("recordFieldTrace", recordFieldTrace),
        ("exportLastTrace", exportLastTrace),
        ("fieldTraceHint", fieldTraceHint),
        ("fieldToolsUnlockedToast", fieldToolsUnlockedToast),
        ("fieldTraceMark", fieldTraceMark),
        ("fieldTraceStop", fieldTraceStop),
        ("fieldTraceRecordingLabel", fieldTraceRecordingLabel),
    ]

    /// Languages carrying machine-assisted translations under review (for About disclosure).
    static let machineTranslatedLangs: Set<Lang> = [.zhHant, .zhHans, .ko]

    /// True when `lang` carries machine-assisted UI strings requiring an About disclosure.
    static func hasMachineTranslations(_ lang: Lang) -> Bool {
        machineTranslatedLangs.contains(lang)
    }

    #if DEBUG
    /// Q8 debug-only inventory of UI string keys carrying machine/initial-draft translations
    /// not yet reviewed by native speakers. Empty in release builds; never render in release UI.
    static let unreviewedStringKeys: [String: [Lang]] = [
        "appName": [.zhHant, .zhHans, .ko],
        "journeyScheduled": [.zhHant, .zhHans, .ko],
        "journeyTimes": [.zhHant, .zhHans, .ko],
        "journeyCheckClock": [.zhHant, .zhHans, .ko],
        "toeiCredit": [.zhHant, .zhHans, .ko],
        "mlitRailCredit": [.zhHant, .zhHans, .ko],
        "searchPlaceholder": [.zhHant, .zhHans, .ko],
        "back": [.zhHant, .zhHans, .ko],
        "cancel": [.zhHant, .zhHans, .ko],
        "close": [.zhHant, .zhHans, .ko],
        "menu": [.zhHant, .zhHans, .ko],
        "language": [.zhHant, .zhHans, .ko],
        "switchLang": [.zhHant, .zhHans, .ko],
        "here": [.zhHant, .zhHans, .ko],
        "youAreHere": [.zhHant, .zhHans, .ko],
        "filterPaid": [.zhHant, .zhHans, .ko],
        "filterFree": [.zhHant, .zhHans, .ko],
        "min": [.zhHant, .zhHans, .ko],
        "lessThanMin": [.zhHant, .zhHans, .ko],
        "floor": [.zhHant, .zhHans, .ko],
        "floors": [.zhHant, .zhHans, .ko],
        "allFloors": [.zhHant, .zhHans, .ko],
        "noResults": [.zhHant, .zhHans, .ko],
        "noResultsHint": [.zhHant, .zhHans, .ko],
        "noMatchFilters": [.zhHant, .zhHans, .ko],
        "resetFilters": [.zhHant, .zhHans, .ko],
        "sameSideOfGates": [.zhHant, .zhHans, .ko],
        "showInsideGates": [.zhHant, .zhHans, .ko],
        "showOutsideGates": [.zhHant, .zhHans, .ko],
        "showOtherFloors": [.zhHant, .zhHans, .ko],
        "filterAccessible": [.zhHant, .zhHans, .ko],
        "pickOnMap": [.zhHant, .zhHans, .ko],
        "undo": [.zhHant, .zhHans, .ko],
        "done": [.zhHant, .zhHans, .ko],
        "outsideStationNote": [.zhHant, .zhHans, .ko],
        "route": [.zhHant, .zhHans, .ko],
        "go": [.zhHant, .zhHans, .ko],
        "goHere": [.zhHant, .zhHans, .ko],
        "startHere": [.zhHant, .zhHans, .ko],
        "stepFreeAccess": [.zhHant, .zhHans, .ko],
        "from": [.zhHant, .zhHans, .ko],
        "to": [.zhHant, .zhHans, .ko],
        "swapEndpoints": [.zhHant, .zhHans, .ko],
        "chooseDestination": [.zhHant, .zhHans, .ko],
        "chooseStart": [.zhHant, .zhHans, .ko],
        "originPrompt": [.zhHant, .zhHans, .ko],
        "destinationPrompt": [.zhHant, .zhHans, .ko],
        "routeStaleOverlay": [.zhHant, .zhHans, .ko],
        "routeWidthUnverified": [.zhHant, .zhHans, .ko],
        "noPosition": [.zhHant, .zhHans, .ko],
        "profile": [.zhHant, .zhHans, .ko],
        "fastest": [.zhHant, .zhHans, .ko],
        "shortest": [.zhHant, .zhHans, .ko],
        "stepFree": [.zhHant, .zhHans, .ko],
        "preferIndoor": [.zhHant, .zhHans, .ko],
        "pickStartOnMapPrompt": [.zhHant, .zhHans, .ko],
        "pickDestinationOnMapPrompt": [.zhHant, .zhHans, .ko],
        "confirm": [.zhHant, .zhHans, .ko],
        "pickedPoint": [.zhHant, .zhHans, .ko],
        "selectedPoint": [.zhHant, .zhHans, .ko],
        "selectedPointHint": [.zhHant, .zhHans, .ko],
        "directionsHere": [.zhHant, .zhHans, .ko],
        "nextFloor": [.zhHant, .zhHans, .ko],
        "previousFloor": [.zhHant, .zhHans, .ko],
        "pickOffMapToast": [.zhHant, .zhHans, .ko],
        "sameEndpointsTitle": [.zhHant, .zhHans, .ko],
        "sameEndpointsBody": [.zhHant, .zhHans, .ko],
        "start": [.zhHant, .zhHans, .ko],
        "stepList": [.zhHant, .zhHans, .ko],
        "noStairs": [.zhHant, .zhHans, .ko],
        "noRouteTitle": [.zhHant, .zhHans, .ko],
        "noRouteBody": [.zhHant, .zhHans, .ko],
        "noRouteHelp": [.zhHant, .zhHans, .ko],
        "noRouteGeneric": [.zhHant, .zhHans, .ko],
        "noRouteFoundTitle": [.zhHant, .zhHans, .ko],
        "noRouteFoundBody": [.zhHant, .zhHans, .ko],
        "remaining": [.zhHant, .zhHans, .ko],
        "nextStep": [.zhHant, .zhHans, .ko],
        "prevStep": [.zhHant, .zhHans, .ko],
        "end": [.zhHant, .zhHans, .ko],
        "moveStartPoint": [.zhHant, .zhHans, .ko],
        "resetStartPoint": [.zhHant, .zhHans, .ko],
        "pickTeleportPrompt": [.zhHant, .zhHans, .ko],
        "teleportedToast": [.zhHant, .zhHans, .ko],
        "startPointResetToast": [.zhHant, .zhHans, .ko],
        "demoWalkSimulator": [.zhHant, .zhHans, .ko],
        "demoWalkHint": [.zhHant, .zhHans, .ko],
        "autoDemoWalk": [.zhHant, .zhHans, .ko],
        "demoWalkStartHint": [.zhHant, .zhHans, .ko],
        "pause": [.zhHant, .zhHans, .ko],
        "resume": [.zhHant, .zhHans, .ko],
        "replay": [.zhHant, .zhHans, .ko],
        "walkSpeed": [.zhHant, .zhHans, .ko],
        "overview": [.zhHant, .zhHans, .ko],
        "headingUp": [.zhHant, .zhHans, .ko],
        "northUpShort": [.zhHant, .zhHans, .ko],
        "routeProgress": [.zhHant, .zhHans, .ko],
        "recenter": [.zhHant, .zhHans, .ko],
        "arrived": [.zhHant, .zhHans, .ko],
        "arrivedShort": [.zhHant, .zhHans, .ko],
        "viewDetails": [.zhHant, .zhHans, .ko],
        "options": [.zhHant, .zhHans, .ko],
        "navNow": [.zhHant, .zhHans, .ko],
        "acceptReroute": [.zhHant, .zhHans, .ko],
        "keepRoute": [.zhHant, .zhHans, .ko],
        "fareGateChange": [.zhHant, .zhHans, .ko],
        "switchToFloor": [.zhHant, .zhHans, .ko],
        "rerouteFromFloor": [.zhHant, .zhHans, .ko],
        "takeStairsAlt": [.zhHant, .zhHans, .ko],
        "fixPosition": [.zhHant, .zhHans, .ko],
        "confirmArrival": [.zhHant, .zhHans, .ko],
        "stepFreeBlockedNav": [.zhHant, .zhHans, .ko],
        "noRouteTripTitle": [.zhHant, .zhHans, .ko],
        "tryRouteAgain": [.zhHant, .zhHans, .ko],
        "doorFront": [.zhHant, .zhHans, .ko],
        "doorRear": [.zhHant, .zhHans, .ko],
        "doorLeft": [.zhHant, .zhHans, .ko],
        "doorRight": [.zhHant, .zhHans, .ko],
        "blockCurrentConnector": [.zhHant, .zhHans, .ko],
        "expandFloors": [.zhHant, .zhHans, .ko],
        "view3d": [.zhHant, .zhHans, .ko],
        "view2d": [.zhHant, .zhHans, .ko],
        "explode": [.zhHant, .zhHans, .ko],
        "northUp": [.zhHant, .zhHans, .ko],
        "locate": [.zhHant, .zhHans, .ko],
        "floorLayers": [.zhHant, .zhHans, .ko],
        "singleFloor": [.zhHant, .zhHans, .ko],
        "explodeLimited": [.zhHant, .zhHans, .ko],
        "floorsAbove": [.zhHant, .zhHans, .ko],
        "floorsBelow": [.zhHant, .zhHans, .ko],
        "floorsGap": [.zhHant, .zhHans, .ko],
        "allFloorsOpen": [.zhHant, .zhHans, .ko],
        "floorsGroupAbove": [.zhHant, .zhHans, .ko],
        "floorsGroupGround": [.zhHant, .zhHans, .ko],
        "floorsGroupBelow": [.zhHant, .zhHans, .ko],
        "onRoute": [.zhHant, .zhHans, .ko],
        "stackedFloors": [.zhHant, .zhHans, .ko],
        "dataPackage": [.zhHant, .zhHans, .ko],
        "synthetic": [.zhHant, .zhHans, .ko],
        "loading": [.zhHant, .zhHans, .ko],
        "loadFailed": [.zhHant, .zhHans, .ko],
        "floorCountUnit": [.zhHant, .zhHans, .ko],
        "stationMap": [.zhHant, .zhHans, .ko],
        "prototypeNote": [.zhHant, .zhHans, .ko],
        "bundled": [.zhHant, .zhHans, .ko],
        "onDevice": [.zhHant, .zhHans, .ko],
        "documentsHint": [.zhHant, .zhHans, .ko],
        "coreInfo": [.zhHant, .zhHans, .ko],
        "selected": [.zhHant, .zhHans, .ko],
        "categoriesHeader": [.zhHant, .zhHans, .ko],
        "searchResults": [.zhHant, .zhHans, .ko],
        "filterThisFloor": [.zhHant, .zhHans, .ko],
        "filterAll": [.zhHant, .zhHans, .ko],
        "walkMinutes": [.zhHant, .zhHans, .ko],
        "resultCountOne": [.zhHant, .zhHans, .ko],
        "resultCountOther": [.zhHant, .zhHans, .ko],
        "formatMinutes": [.zhHant, .zhHans, .ko],
        "formatRemaining": [.zhHant, .zhHans, .ko],
        "formatArrival": [.zhHant, .zhHans, .ko],
        "formatGateOne": [.zhHant, .zhHans, .ko],
        "formatGateMany": [.zhHant, .zhHans, .ko],
        "rerouteOfferDelta": [.zhHant, .zhHans, .ko],
        "rerouteOfferPlain": [.zhHant, .zhHans, .ko],
        "wrongFloorHeadline": [.zhHant, .zhHans, .ko],
        "switchToFloorLabel": [.zhHant, .zhHans, .ko],
        "rerouteFromFloorLabel": [.zhHant, .zhHans, .ko],
        "elevatorWaitPrompt": [.zhHant, .zhHans, .ko],
        "wrongStopBadge": [.zhHant, .zhHans, .ko],
        "voiceGuidance": [.zhHant, .zhHans, .ko],
        "voiceOff": [.zhHant, .zhHans, .ko],
        "voiceAlerts": [.zhHant, .zhHans, .ko],
        "voiceFull": [.zhHant, .zhHans, .ko],
        "voiceAuto": [.zhHant, .zhHans, .ko],
        "speakerMuted": [.zhHant, .zhHans, .ko],
        "headphonesAlerts": [.zhHant, .zhHans, .ko],
        "haptics": [.zhHant, .zhHans, .ko],
        "prepareHaptics": [.zhHant, .zhHans, .ko],
        "feelTurnPatterns": [.zhHant, .zhHans, .ko],
        "testTurnLeft": [.zhHant, .zhHans, .ko],
        "testTurnRight": [.zhHant, .zhHans, .ko],
        "arrivedOnFloor": [.zhHant, .zhHans, .ko],
        "fixMyLocation": [.zhHant, .zhHans, .ko],
        "fixSheetTitle": [.zhHant, .zhHans, .ko],
        "fixSheetHint": [.zhHant, .zhHans, .ko],
        "signCodeLabel": [.zhHant, .zhHans, .ko],
        "signCodePlaceholder": [.zhHant, .zhHans, .ko],
        "signCodeSubmit": [.zhHant, .zhHans, .ko],
        "signCodeNotFound": [.zhHant, .zhHans, .ko],
        "paidZone": [.zhHant, .zhHans, .ko],
        "freeZone": [.zhHant, .zhHans, .ko],
        "liveSensors": [.zhHant, .zhHans, .ko],
        "tripRecording": [.zhHant, .zhHans, .ko],
        "tripRecordingHint": [.zhHant, .zhHans, .ko],
        "motionPermission": [.zhHant, .zhHans, .ko],
        "locationPermission": [.zhHant, .zhHans, .ko],
        "aboutSection": [.zhHant, .zhHans, .ko],
        "howToUse": [.zhHant, .zhHans, .ko],
        "termsOfUse": [.zhHant, .zhHans, .ko],
        "privacyPolicy": [.zhHant, .zhHans, .ko],
        "contactFeedback": [.zhHant, .zhHans, .ko],
        "openSourceLicences": [.zhHant, .zhHans, .ko],
        "appVersion": [.zhHant, .zhHans, .ko],
        "contentVersion": [.zhHant, .zhHans, .ko],
        "contentVersionFormat": [.zhHant, .zhHans, .ko],
        "contentVersionUnloaded": [.zhHant, .zhHans, .ko],
        "machineTranslationTitle": [.zhHant, .zhHans, .ko],
        "machineTranslationNotice": [.zhHant, .zhHans, .ko],
        "legalPlaceholderBadge": [.zhHant, .zhHans, .ko],
        "termsPlaceholderBody": [.zhHant, .zhHans, .ko],
        "privacyPlaceholderBody": [.zhHant, .zhHans, .ko],
        "contactPlaceholderBody": [.zhHant, .zhHans, .ko],
        "licencesIntro": [.zhHant, .zhHans, .ko],
        "consentTitle": [.zhHant, .zhHans, .ko],
        "consentBody": [.zhHant, .zhHans, .ko],
        "agreeAndContinue": [.zhHant, .zhHans, .ko],
        "tutorialTitle": [.zhHant, .zhHans, .ko],
        "tutorialSkip": [.zhHant, .zhHans, .ko],
        "tutorialGetStarted": [.zhHant, .zhHans, .ko],
        "tutorialPlaceholderCaption": [.zhHant, .zhHans, .ko],
        "tutorialCard1Title": [.zhHant, .zhHans, .ko],
        "tutorialCard1Body": [.zhHant, .zhHans, .ko],
        "tutorialCard2Title": [.zhHant, .zhHans, .ko],
        "tutorialCard2Body": [.zhHant, .zhHans, .ko],
        "tutorialCard3Title": [.zhHant, .zhHans, .ko],
        "tutorialCard3Body": [.zhHant, .zhHans, .ko],
        "tutorialCard4Title": [.zhHant, .zhHans, .ko],
        "tutorialCard4Body": [.zhHant, .zhHans, .ko],
        "developerSection": [.zhHant, .zhHans, .ko],
        "developerDebugOnlyHint": [.zhHant, .zhHans, .ko],
        "q8UnreviewedInspector": [.zhHant, .zhHans, .ko],
        "q8UnreviewedCount": [.zhHant, .zhHans, .ko],
        "q8AllReviewed": [.zhHant, .zhHans, .ko],
        "dialogOk": [.zhHant, .zhHans, .ko],
        "noPositionBody": [.zhHant, .zhHans, .ko],
        "pickWhereIAm": [.zhHant, .zhHans, .ko],
        "positionUpdatedToast": [.zhHant, .zhHans, .ko],
        "zoneConfirmedToast": [.zhHant, .zhHans, .ko],
        "zoneAmbiguousPrompt": [.zhHant, .zhHans, .ko],
        "zoneAmbiguousBody": [.zhHant, .zhHans, .ko],
        "positionApproximate": [.zhHant, .zhHans, .ko],
        "positionAmbiguous": [.zhHant, .zhHans, .ko],
        "loadingStation": [.zhHant, .zhHans, .ko],
        "clearPosition": [.zhHant, .zhHans, .ko],
        "clearPositionConfirm": [.zhHant, .zhHans, .ko],
        "showDemoControls": [.zhHant, .zhHans, .ko],
        "routeEnded": [.zhHant, .zhHans, .ko],
        "sensorPermissionDenied": [.zhHant, .zhHans, .ko],
        "openSettings": [.zhHant, .zhHans, .ko],
        "reducedAccuracyHint": [.zhHant, .zhHans, .ko],
        "fieldDiagnosticsSection": [.zhHant, .zhHans, .ko],
        "recordFieldTrace": [.zhHant, .zhHans, .ko],
        "exportLastTrace": [.zhHant, .zhHans, .ko],
        "fieldTraceHint": [.zhHant, .zhHans, .ko],
        "fieldToolsUnlockedToast": [.zhHant, .zhHans, .ko],
        "fieldTraceMark": [.zhHant, .zhHans, .ko],
        "fieldTraceStop": [.zhHant, .zhHans, .ko],
        "fieldTraceRecordingLabel": [.zhHant, .zhHans, .ko],
        "category.restroom": [.zhHant, .zhHans, .ko],
        "category.locker": [.zhHant, .zhHans, .ko],
        "category.elevator": [.zhHant, .zhHans, .ko],
        "category.escalator": [.zhHant, .zhHans, .ko],
        "category.stairs": [.zhHant, .zhHans, .ko],
        "category.gate": [.zhHant, .zhHans, .ko],
        "category.food": [.zhHant, .zhHans, .ko],
        "category.platform": [.zhHant, .zhHans, .ko],
        "category.exit": [.zhHant, .zhHans, .ko],
        "category.shop": [.zhHant, .zhHans, .ko],
        "category.info": [.zhHant, .zhHans, .ko],
        "category.firstaid": [.zhHant, .zhHans, .ko],
        "category.other": [.zhHant, .zhHans, .ko],
    ]
    #else
    static let unreviewedStringKeys: [String: [Lang]] = [:]
    #endif
}

/// Category names for a POI's `category`, generated from `i18n/strings.json`.
func categoryLabel(_ category: String) -> L10n {
    switch category {
    case "restroom", "toilet": return L10n("トイレ", "Restrooms", zhHant: "廁所", zhHans: "洗手间", ko: "화장실")
    case "locker", "coinlocker": return L10n("コインロッカー", "Coin lockers", zhHant: "寄物櫃", zhHans: "寄存柜", ko: "물품보관함")
    case "elevator": return L10n("エレベーター", "Elevators", zhHant: "電梯", zhHans: "电梯", ko: "엘리베이터")
    case "escalator": return L10n("エスカレーター", "Escalator", zhHant: "電扶梯", zhHans: "自动扶梯", ko: "에스컬레이터")
    case "stairs": return L10n("階段", "Stairs", zhHant: "樓梯", zhHans: "楼梯", ko: "계단")
    case "gate", "faregate": return L10n("改札", "Ticket gates", zhHant: "驗票閘門", zhHans: "检票闸机", ko: "개찰구")
    case "food", "restaurant", "cafe": return L10n("カフェ・食事", "Cafes & food", zhHant: "咖啡・餐飲", zhHans: "咖啡·餐饮", ko: "카페·식사")
    case "platform": return L10n("のりば", "Platforms", zhHant: "月台", zhHans: "站台", ko: "승강장")
    case "exit", "entrance": return L10n("出口", "Exits", zhHant: "出口", zhHans: "出口", ko: "출구")
    case "shop", "retail": return L10n("ショップ", "Shops", zhHant: "商店", zhHans: "商店", ko: "상점")
    case "info", "information", "ticketing": return L10n("案内・きっぷ", "Info & tickets", zhHant: "服務台・票務", zhHans: "咨询·票务", ko: "안내·승차권")
    case "firstaid": return L10n("救護", "First aid", zhHant: "急救站", zhHans: "急救站", ko: "구호실")
    default: return L10n("施設", "Place", zhHant: "設施", zhHans: "设施", ko: "시설")
    }
}
