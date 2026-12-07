package dev.kanizu.nav.core

import dev.kanizu.nav.state.GUIDANCE_JSON
import dev.kanizu.nav.state.PACKAGE_INFO_JSON
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

class CoreModelsTest {
    @Test
    fun package_info_and_guidance_parse_and_ignore_fields_they_do_not_know() {
        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        assertEquals("Test Station", info.name.get(Lang.En))
        assertEquals(listOf("B1F", "1F"), info.floors.map { it.shortName })
        val plan = KnzJson.decodeFromString<RoutePlan>("""{"outcome":"route","distance_m":70,"duration_s":60,"guidance":$GUIDANCE_JSON}""")
        assertTrue(plan.isRoute)
        assertEquals(70.0, plan.guidance!!.totalM, 1e-9)
        assertEquals("右に曲がり40m進む", plan.guidance!!.steps[2].instruction.get(Lang.Ja))
    }

    @Test
    fun l10n_falls_back_and_names_the_other_language() {
        val both = L10n("改札", "Gate")
        assertEquals("Gate", both.other(Lang.Ja))
        assertNull(L10n("1F", "1F").other(Lang.Ja))
        assertEquals("only", L10n("", "only").get(Lang.Ja))
    }

    @Test
    fun a_frame_is_read_at_the_offsets_of_knz_ffi_h() {
        val b = ByteBuffer.allocate(MapFrame.FRAME_BYTES + 2 * MapFrame.LABEL_BYTES).order(ByteOrder.LITTLE_ENDIAN)
        b.putInt(0, MapFrame.FRAME_BYTES)
        b.put(4, MapFrame.PACING_SLOW.toByte())
        b.put(5, 3)
        b.put(6, MapFrame.VIEW_OBLIQUE_3D.toByte())
        b.put(7, MapFrame.SURFACE_PRESENTED.toByte())
        b.putInt(8, 2)
        b.putInt(12, 5)
        b.putLong(16, 7L)
        b.putInt(32, 40)
        b.put(36, (MapFrame.POSITION_PRESENT or MapFrame.POSITION_FLOOR_SHOWN or MapFrame.POSITION_HAS_HEADING).toByte())
        b.put(38, 0xff.toByte())
        b.putFloat(40, 120.5f)
        b.putFloat(44, 300.25f)
        b.putFloat(52, 1.5f)
        b.putLong(64, 42L)
        b.put(72, MapFrame.LOAD_STAGE_2_MESHES.toByte())
        b.put(73, 1)
        b.put(74, 2)
        b.put(75, 4)
        b.putInt(76, 0x05)
        b.putInt(80, 0x0f)
        b.putFloat(84, 0.75f)
        b.putInt(88, MapFrame.PIP_ACTIVE or MapFrame.PIP_READY or MapFrame.PIP_ELEVATOR)
        b.putInt(92, 2)
        for (i in 0 until 2) {
            val at = MapFrame.FRAME_BYTES + i * 20
            b.putShort(at, 20)
            b.put(at + 2, i.toByte())
            b.put(at + 3, (if (i == 1) MapFrame.LABEL_SELECTED else 0).toByte())
            b.putInt(at + 4, 10 + i)
            b.putFloat(at + 8, 1f + i)
            b.putFloat(at + 12, 2f + i)
        }
        val frame = MapFrame.read(b)
        assertEquals(MapFrame.PACING_SLOW, frame.pacing)
        assertEquals(3, frame.activeFloor)
        assertEquals(7L, frame.packageGeneration)
        assertEquals(MapFrame.LOAD_STAGE_2_MESHES, frame.loadStage)
        assertTrue(frame.activeFloor3D)
        assertEquals(2, frame.readyFloorsCount)
        assertEquals(4, frame.totalFloorsCount)
        assertEquals(0x05, frame.floors3dMask)
        assertEquals(0x0f, frame.floorsPlanMask)
        assertEquals(0.75f, frame.loadI, 1e-6f)
        assertTrue(frame.pipActive)
        assertTrue(frame.pipReady)
        assertTrue(frame.pipElevator)
        assertEquals(2, frame.pipTransitionIndex)
        val p = frame.position!!
        assertEquals(255, p.floor)
        assertEquals(120.5f, p.xPt)
        assertEquals(1.5f, p.headingScreenRad)
        assertEquals(42L, p.seq)
        assertTrue(p.floorShown)
        assertFalse(p.stale)
        assertEquals(listOf(10, 11), frame.labels.map { it.labelId })
        assertTrue(frame.labels[1].selected)

        // Setting KNZ_POSITION_STALE (0x20) marks the anchor stale without changing layout.
        b.put(36, (MapFrame.POSITION_PRESENT or MapFrame.POSITION_FLOOR_SHOWN or MapFrame.POSITION_STALE).toByte())
        val staleFrame = MapFrame.read(b)
        assertTrue(staleFrame.position!!.stale)
    }

    @Test
    fun marker_records_come_apart_from_the_catalog_labels() {
        val b = ByteBuffer.allocate(MapFrame.FRAME_BYTES + 3 * MapFrame.LABEL_BYTES).order(ByteOrder.LITTLE_ENDIAN)
        b.putInt(0, MapFrame.FRAME_BYTES)
        b.putInt(8, 3)
        // Markers lead the records: a floor-change bubble and a pin, then a label whose catalog index is the pin's id.
        val records = listOf(
            Triple(MapFrame.MARKER_TRANSITION_NEXT, MapFrame.LABEL_MARKER, 2),
            Triple(MapFrame.MARKER_DESIGNATED_POINT, MapFrame.LABEL_MARKER, 1),
            Triple(0, MapFrame.LABEL_SELECTED, 1),
        )
        for ((i, r) in records.withIndex()) {
            val at = MapFrame.FRAME_BYTES + i * 20
            b.putShort(at, 20)
            b.put(at + 2, r.first.toByte())
            b.put(at + 3, r.second.toByte())
            b.putInt(at + 4, r.third)
            b.putFloat(at + 8, 10f * i)
            b.putFloat(at + 12, 20f * i)
        }
        val frame = MapFrame.read(b)
        assertEquals(listOf(2 to MapFrame.MARKER_TRANSITION_NEXT, 1 to MapFrame.MARKER_DESIGNATED_POINT), frame.markers.map { it.id to it.markerClass })
        assertEquals(10f, frame.markers[1].xPt)
        assertEquals(listOf(1), frame.labels.map { it.labelId })
        assertTrue(frame.labels.single().selected)
    }
}
