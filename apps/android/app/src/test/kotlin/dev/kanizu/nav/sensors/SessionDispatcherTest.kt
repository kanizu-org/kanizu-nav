package dev.kanizu.nav.sensors

import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Test

class SessionDispatcherTest {
    @Test
    fun a_blocking_call_fails_with_the_sessions_own_error_and_code() {
        val refusal = KnzException(KnzException.ERROR, """{"code":"no_active_route","message":"no route is active"}""".toByteArray())
        SessionDispatcher(JsonCaller { _, _ -> throw refusal }).use { dispatcher ->
            val error = assertThrows(KnzException::class.java) { dispatcher.call("route.warnings", "{}") }
            assertSame(refusal, error)
            assertEquals("no_active_route", error.code)
        }
    }
}
