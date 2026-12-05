package dev.kanizu.nav

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.atomic.AtomicReference

/**
 * Builds closeable values on [worker], where the latest request wins. Starting
 * a load cancels the one before it. A value that is built but not handed to
 * `install`, because a newer load or the end of [scope] cancelled its own, is
 * closed. Call [start] from [scope]'s thread.
 */
class LatestLoad<T : AutoCloseable>(private val scope: CoroutineScope, private val worker: CoroutineDispatcher) {
    private var job: Job? = null

    fun start(build: () -> T, install: (T) -> Unit, failed: (Throwable) -> Unit): Job {
        job?.cancel()
        return scope.launch {
            // Native builds cannot be interrupted: a cancelled withContext still waits for build() to
            // return, then drops its result. The slot keeps that result reachable for the finally.
            val slot = AtomicReference<T?>()
            try {
                withContext(worker) { slot.set(build()) }
                install(slot.getAndSet(null)!!)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                failed(e)
            } finally {
                slot.getAndSet(null)?.close()
            }
        }.also { job = it }
    }
}
