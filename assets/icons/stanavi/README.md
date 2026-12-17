# Sta.Navi icons

The shells use 22×22 facility squares (`facility/map_facility_*.svg`) in preference to POI pins (`poi/poi_default_*.svg`) with the same stem. Floor-access markers live in `floor_access/map_floor_access_*.svg`.

Web imports the SVGs directly. iOS uses `stanavi_<stem>.imageset` in `Assets.xcassets`. Android uses `res/drawable/ic_stanavi_<stem>.xml`.

The project owner's company owns these icons. They are not third-party assets, and may be used in Kanizu and in its companion navigation shells.

`poi/poi_default_beacon.svg` was drawn in the same style to represent Bluetooth beacons.

`stanavi_icon_of_raw` and `stanavi_icon_of_category` in [`crates/knz-core/src/search/category.rs`](../../../crates/knz-core/src/search/category.rs) map a POI category or raw sub-kind to its canonical icon identifier.
