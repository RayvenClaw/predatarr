package at.linuxio.predatarr

import androidx.activity.ComponentActivity
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import at.linuxio.predatarr.data.Found
import at.linuxio.predatarr.data.FoundIn
import at.linuxio.predatarr.ui.Frame
import at.linuxio.predatarr.ui.Nav
import at.linuxio.predatarr.ui.Page
import at.linuxio.predatarr.ui.Shell
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** What makes an app hard to use: too small to hit, and without a name for those who hear instead of see. */
@RunWith(AndroidJUnit4::class)
class AccessTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val app: App = ApplicationProvider.getApplicationContext()

    private fun SemanticsNode.words() = (config.getOrNull(SemanticsProperties.ContentDescription).orEmpty() + config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text }).joinToString(" ").trim()

    @Test fun `everything that can be tapped is large enough and has a name`() = Example().use { example ->
        app.enter(example.link, Example.KEY)
        lateinit var shell: Shell
        rule.setContent {
            val scope = rememberCoroutineScope()
            shell = remember { Shell(app, Nav(), scope) { Example.NOW } }
            Frame(shell)
        }
        val pages = listOf(
            Page.Start, Page.Findings, Page.Downloads, Page.Library, Page.OneItem(11), Page.OneTitle(21), Page.OneTitle(22), Page.OneInstance(1), Page.OneInstance(2), Page.Problems, Page.Upcoming, Page.Activity,
            Page.FindTitle("movie"), Page.AddTitle(Found("series", "A Winter in Reykjavik", instances = listOf(FoundIn(2)))), Page.FindRelease(), Page.Setup, Page.Alerts, Page.Server, Page.About, Page.OneLicence(0),
        )
        val faults = mutableListOf<String>()
        var seen = 0
        for ((i, page) in (pages + TourTest.pages).withIndex()) {
            if (i == pages.size) example.made = Example.Made.FULL
            rule.runOnUiThread { shell.go(page) }
            repeat(10) { Thread.sleep(20); rule.waitForIdle() }
            val density = rule.density.density
            for (node in rule.onAllNodes(hasClickAction()).fetchSemanticsNodes()) {
                val area = node.touchBoundsInRoot
                // cut off by the edge of the page
                if (area.isEmpty || node.boundsInRoot.height < node.size.height || node.boundsInRoot.width < node.size.width) continue
                seen++
                if (area.width < 47.5f * density || area.height < 47.5f * density) faults += "$page: \"${node.words()}\" is ${(area.width / density).toInt()} x ${(area.height / density).toInt()} dp"
                if (node.words().isEmpty() && node.config.getOrNull(SemanticsActions.SetText) == null) faults += "$page: something without a name at ${node.boundsInRoot}"
            }
        }
        check(seen > 120) { "only $seen things were looked at" }
        assertEquals(emptyList<String>(), faults.distinct())
    }
}
