package dev.kanizu.nav.sensors

import dev.kanizu.nav.core.JsonCaller
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.withContext
import java.io.Closeable
import java.util.concurrent.Executors

class SessionDispatcher(private val session: JsonCaller) : Closeable {
    private val executor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "knz-session-serial").apply { isDaemon = true }
    }
    private val dispatcher = executor.asCoroutineDispatcher()

    suspend fun call(method: String, payload: String): String = withContext(dispatcher) {
        session.call(method, payload)
    }

    fun callBlocking(method: String, payload: String): String = session.call(method, payload)

    override fun close() {
        executor.shutdown()
    }
}
