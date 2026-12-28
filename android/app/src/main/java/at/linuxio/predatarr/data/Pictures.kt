package at.linuxio.predatarr.data

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl

/** Posters. The connection keeps their files as long as the server allows it, and this the ones seen last. */
class Pictures {
    private val seen = object : LruCache<String, Bitmap>((Runtime.getRuntime().maxMemory() / 8).toInt()) {
        override fun sizeOf(key: String, value: Bitmap) = value.allocationByteCount
    }

    private fun name(url: HttpUrl, width: Int) = "$width $url"

    fun known(url: HttpUrl, width: Int): ImageBitmap? = seen.get(name(url, width))?.asImageBitmap()

    /** null if there is none: a poster is never worth a message. */
    suspend fun load(api: Api, url: HttpUrl, width: Int): ImageBitmap? = known(url, width) ?: try {
        val bytes = api.bytes(url)
        withContext(Dispatchers.Default) { decode(bytes, width) }?.also { seen.put(name(url, width), it) }?.asImageBitmap()
    } catch (_: IOException) {
        null
    }

    private fun decode(bytes: ByteArray, width: Int): Bitmap? {
        val size = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, size)
        if (size.outWidth <= 0) return null
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = Integer.highestOneBit((size.outWidth / width).coerceAtLeast(1)) })
    }

    fun forget() = seen.evictAll()
}
