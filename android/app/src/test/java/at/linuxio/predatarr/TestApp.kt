package at.linuxio.predatarr

import android.graphics.Bitmap
import at.linuxio.predatarr.data.Vault
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer

/**
 * Robolectric takes this one in place of [App], because of its name. Its native library must be loaded by the main
 * thread; if a background thread of the app is first, the whole test process dies now and then.
 */
class TestApp : App() {
    /** There is no key store here. It turns the text round, so that a test sees whether it was sealed at all. */
    override val vault = object : Vault {
        override fun seal(text: String) = text.reversed()
        override fun open(sealed: String) = sealed.reversed()
    }
    override val device = "Test phone"

    override fun onCreate() {
        val one = Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888)
        // this looks up the classes of buffers, which is a step of its own
        one.copyPixelsToBuffer(ByteBuffer.allocateDirect(4))
        one.compress(Bitmap.CompressFormat.JPEG, 50, ByteArrayOutputStream())
        super.onCreate()
    }
}
