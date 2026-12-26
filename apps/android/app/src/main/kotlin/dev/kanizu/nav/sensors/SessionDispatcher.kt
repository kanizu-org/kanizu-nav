package dev.kanizu.nav.sensors

import dev.kanizu.nav.core.JsonCaller
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.withContext
import java.io.Closeable
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Serialises every [JsonCaller] call on a dedicated single-thread executor so
 * 4 Hz live sensor batches and UI actions never race or bypass serialisation.
 */
class SessionDispatcher(private val session: JsonCaller) : JsonCaller, Closeable {
    private val executor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "knz-session-serial").apply { isDaemon = true }
    }
    private val dispatcher = executor.asCoroutineDispatcher()
    private val closed = AtomicBoolean(false)

    override fun call(method: String, payload: String): String = callBlocking(method, payload)

    suspend fun callAsync(method: String, payload: String): String = withContext(dispatcher) {
        check(!closed.get()) { "session is closed" }
        session.call(method, payload)
    }

    /** Fails with the session's own error, as a direct call would, not the executor's wrapper around it. */
    fun callBlocking(method: String, payload: String): String {
        val answer = executor.submit<String> {
            check(!closed.get()) { "session is closed" }
            session.call(method, payload)
        }
        return try {
            answer.get()
        } catch (e: ExecutionException) {
            throw e.cause ?: e
        }
    }

    /**
     * Drains every in-flight and queued call on the serial executor before closing [target]
     * and shutting down the executor, preventing `KnzNative.sessionFree` from racing an
     * in-flight `KnzNative.sessionCall`.
     */
    fun closeSession(target: AutoCloseable? = session as? AutoCloseable) {
        if (!closed.compareAndSet(false, true)) return
        val ranClose = AtomicBoolean(false)
        runCatching {
            executor.submit {
                if (ranClose.compareAndSet(false, true)) {
                    target?.close()
                }
            }.get()
        }
        dispatcher.close()
        runCatching { executor.awaitTermination(5, TimeUnit.SECONDS) }
        if (ranClose.compareAndSet(false, true)) {
            runCatching { target?.close() }
        }
    }

    override fun close() {
        closeSession(session as? AutoCloseable)
    }
}
