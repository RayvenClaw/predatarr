package at.linuxio.predatarr

import at.linuxio.predatarr.data.Action
import at.linuxio.predatarr.data.Problem
import at.linuxio.predatarr.data.Told
import at.linuxio.predatarr.notify.Now
import at.linuxio.predatarr.notify.news
import at.linuxio.predatarr.ui.ago
import at.linuxio.predatarr.ui.size
import org.junit.Assert.assertEquals
import org.junit.Test

/** What is told, and that it is told once. */
class NewsTest {
    private val disk = Problem("disk_low", "error")

    @Test fun `new things are told once`() {
        val now = Now(listOf(Action(8, title = "B"), Action(7, title = "A")), listOf(disk), 2)
        val (first, told) = now.news(Told())
        assertEquals(listOf("2 downloads to review", "Free disk space on the data volume is low", "2 upcoming titles to review"), first.map { it.title })
        assertEquals(emptyList<Any>(), now.news(told).first)
        val (next, _) = Now(listOf(Action(9, title = "C"), Action(8, title = "B")), listOf(disk), 1).news(told)
        assertEquals(listOf("A download to review" to "C"), next.map { it.title to it.text })
    }

    @Test fun `a problem that comes back is told again`() {
        val (_, told) = Now(null, listOf(disk), null).news(Told(5, emptySet(), 3))
        assertEquals(5L to 3, told.download to told.upcoming)
        val (_, solved) = Now(null, emptyList(), null).news(told)
        assertEquals(1, Now(null, listOf(disk), null).news(solved).first.size)
    }

    @Test fun `times and sizes in words`() {
        assertEquals("never", ago(null, 100))
        assertEquals("just now", ago(90, 100))
        assertEquals("in a moment", ago(110, 100, coming = true))
        assertEquals("1 minute ago", ago(1000, 1060))
        assertEquals("in 3 hours", ago(1000 + 3 * 3600, 1000))
        assertEquals("2 days ago", ago(1, 2 * 86400 + 1))
        assertEquals("512 B", size(512))
    }
}
