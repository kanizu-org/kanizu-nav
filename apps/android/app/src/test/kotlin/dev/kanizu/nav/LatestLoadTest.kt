package dev.kanizu.nav

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExecutorCoroutineDispatcher
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

class LatestLoadTest {
    /** Stands in for a package + session + map set. */
    private class Handle(val name: String) : AutoCloseable {
        @Volatile var closed = false
        override fun close() {
            check(!closed) { "$name closed twice" }
            closed = true
        }
    }

    private val main: ExecutorCoroutineDispatcher = Executors.newSingleThreadExecutor().asCoroutineDispatcher()
    private val worker: ExecutorCoroutineDispatcher = Executors.newFixedThreadPool(2).asCoroutineDispatcher()
    private val scope = CoroutineScope(SupervisorJob() + main)
    private val loads = LatestLoad<Handle>(scope, worker)
    private val installed: MutableList<String> = Collections.synchronizedList(mutableListOf())
    private val failures: MutableList<Throwable> = Collections.synchronizedList(mutableListOf())

    @After
    fun tearDown() {
        scope.cancel()
        main.close()
        worker.close()
    }

    /** A build that blocks, like a native open, until [release] is counted down. */
    private fun blockingBuild(handle: Handle, started: CountDownLatch, release: CountDownLatch): () -> Handle = {
        started.countDown()
        release.await(5, TimeUnit.SECONDS)
        handle
    }

    /** Starts a load on the scope's thread, as the view model does from the UI thread. */
    private fun start(build: () -> Handle) = runBlocking(main) {
        loads.start(build, install = { installed += it.name }, failed = { failures += it })
    }

    @Test
    fun a_newer_pick_wins_and_the_superseded_result_is_closed() = runBlocking {
        val slow = Handle("slow")
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        val first = start(blockingBuild(slow, started, release))
        assertTrue(started.await(5, TimeUnit.SECONDS))

        val fast = Handle("fast")
        val second = start { fast }
        withTimeout(5_000) { second.join() }
        release.countDown() // the superseded build finishes after the newer one was installed
        withTimeout(5_000) { first.join() }

        assertEquals(listOf("fast"), installed)
        assertTrue("the superseded set is freed", slow.closed)
        assertFalse("the installed set is the caller's", fast.closed)
        assertTrue(failures.isEmpty())
    }

    @Test
    fun a_load_cancelled_with_its_scope_closes_what_it_built() = runBlocking {
        val orphan = Handle("orphan")
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        val job = start(blockingBuild(orphan, started, release))
        assertTrue(started.await(5, TimeUnit.SECONDS))

        scope.cancel() // onCleared while the package is still being opened
        release.countDown()
        withTimeout(5_000) { job.join() }

        assertTrue(installed.isEmpty())
        assertTrue("the cancelled set is freed", orphan.closed)
    }

    @Test
    fun a_failed_build_reports_and_installs_nothing() = runBlocking {
        val job = start { error("corrupt package") }
        withTimeout(5_000) { job.join() }
        assertTrue(installed.isEmpty())
        assertEquals("corrupt package", failures.single().message)
    }
}
