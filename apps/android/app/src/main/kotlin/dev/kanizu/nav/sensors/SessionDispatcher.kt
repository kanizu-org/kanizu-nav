package dev.kanizu.nav.sensors

import dev.kanizu.nav.core.JsonCaller
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.withContext
import java.io.Closeable
import java.util.concurrent.Executors

/**
 * Serialises every [JsonCaller] call on a dedicated single-thread executor so
 * 4 Hz live sensor batches and UI actions never race or bypass serialisation.
 */
class SessionDispatcher(private val session: JsonCaller) : JsonCaller, Closeable {
    private val executor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "knz-session-serial").apply { isDaemon = true }
    }
    private val dispatcher = executor.asCoroutineDispatcher()

    override fun call(method: String, payload: String): String = callBlocking(method, payload)

    suspend fun callAsync(method: String, payload: String): String = withContext(dispatcher) {
        session.call(method, payload)
    }

    fun callBlocking(method: String, payload: String): String =
        executor.submit<String> { session.call(method, payload) }.get()

    override fun close() {
        dispatcher.close()
    }
}
