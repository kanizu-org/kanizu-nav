package dev.kanizu.nav

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.kanizu.nav.core.FrameBuffer
import dev.kanizu.nav.core.KnzException
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.KnzMap
import dev.kanizu.nav.core.KnzPackage
import dev.kanizu.nav.core.KnzSession
import dev.kanizu.nav.core.LabelCatalog
import dev.kanizu.nav.core.MapFrame
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.PositionResult
import dev.kanizu.nav.core.RoutePlan
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/**
 * Drives the real libknz_ffi.so through the JNI glue on the device: open the
 * bundled synthetic fixture, plan both profiles, walk the route, and draw
 * frames into a map that has no surface (they are skipped, not failed).
 */
@RunWith(AndroidJUnit4::class)
class KnzJniSmokeTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    private fun fixture(): File = File(context.cacheDir, "smoke.knznav").also { out ->
        context.assets.open("fixtures/sample-interchange.knznav").use { input -> out.outputStream().use { input.copyTo(it) } }
    }

    @Test
    fun opens_the_fixture_plans_routes_and_renders_without_a_surface() {
        assertEquals(4, KnzPackage.abiVersion)
        KnzPackage.open(fixture()).use { pkg ->
            val info = KnzJson.decodeFromString<PackageInfo>(pkg.describe("info"))
            assertEquals(4, info.floors.size)
            KnzSession(pkg).use { session ->
                val plan = { profile: String ->
                    KnzJson.decodeFromString<RoutePlan>(
                        session.call(
                            "route.plan",
                            """{"from":{"poi_id":"poi-entrance-sw"},"to":{"poi_id":"poi-platform-3"},"profile":"$profile","now_unix_ms":1800000000000}""",
                        ),
                    )
                }
                val stepFree = plan("step_free")
                assertTrue(stepFree.isRoute)
                assertTrue("a step-free answer has no steps", stepFree.stepFree)
                val shortest = plan("shortest")
                assertTrue(shortest.isRoute)
                assertTrue(shortest.distanceM <= stepFree.distanceM + 1e-6)
                assertTrue(shortest.guidance!!.steps.isNotEmpty())

                val walked = KnzJson.decodeFromString<PositionResult>(session.call("position.scrub", """{"progress_m":40,"timestamp_ms":1}"""))
                assertEquals(40.0, walked.routeProgress!!.progressM, 0.5)

                KnzMap(pkg, session).use { map ->
                    val catalog = KnzJson.decodeFromString<LabelCatalog>(map.call("map.labels_catalog", ""))
                    assertTrue(catalog.labels.size > 20)
                    map.call("map.fly_to", """{"east":0,"north":0,"span_m":120}""")
                    val buffer = FrameBuffer(64)
                    map.renderFrame(1f / 60f, buffer)
                    val frame = MapFrame.read(buffer.buffer)
                    assertEquals(MapFrame.SURFACE_SKIPPED, frame.surfaceStatus)
                    assertNotNull("the walked position is projected", frame.position)
                    assertEquals(info.generation, frame.packageGeneration)

                    // Single floor / All floors cross JNI as a JSON command: no ABI change.
                    val view = { json: String -> KnzJson.parseToJsonElement(json).jsonObject }
                    assertEquals("single_floor", view(map.call("map.set_mode", """{"mode":"oblique_3d"}"""))["cutaway_mode"]!!.jsonPrimitive.content)
                    map.call("map.set_explode", """{"factor":2.0}""")
                    val stack = view(map.call("map.set_cutaway_mode", """{"mode":"stack"}"""))
                    assertEquals("stack", stack["cutaway_mode"]!!.jsonPrimitive.content)
                    assertEquals(2.0, stack["explode_requested"]!!.jsonPrimitive.double, 1e-6)
                    assertEquals("invalid_argument", assertThrows(KnzException::class.java) { map.call("map.set_cutaway_mode", """{"mode":"sideways"}""") }.code)
                }
                session.call("route.clear", "")
                val error = assertThrows(KnzException::class.java) { session.call("position.scrub", """{"progress_m":1,"timestamp_ms":2}""") }
                assertEquals("no_active_route", error.code)
            }
        }
    }

    @Test
    fun errors_cross_jni_as_typed_exceptions() {
        val error = assertThrows(KnzException::class.java) { KnzPackage.open(File(context.cacheDir, "missing.knznav")) }
        assertEquals(KnzException.ERROR, error.status)
        KnzPackage.open(fixture()).use { pkg ->
            KnzSession(pkg).use { session ->
                assertEquals("unknown_method", assertThrows(KnzException::class.java) { session.call("route.teleport", "{}") }.code)
            }
        }
    }
}
