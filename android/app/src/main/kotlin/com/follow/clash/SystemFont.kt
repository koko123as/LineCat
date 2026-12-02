package com.follow.clash

import android.content.Context
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.fonts.Font
import android.graphics.text.TextRunShaper
import android.os.Build
import android.os.LocaleList
import android.system.Os
import android.util.Xml
import androidx.annotation.RequiresApi
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Locale
import org.xmlpull.v1.XmlPullParser

/** fontique (Slint's font finder) takes Roboto as Android's sans-serif whatever the device sets; Slint reads these
 *  variables when it builds its font collection on the native thread, so they name the system's own files first. */
object SystemFont {
    private const val LATIN = "Aa"
    private const val HAN = "中文"
    // fontique maps emoji only to a family named "Noto Color Emoji", which misses vendor faces and the separate flags face.
    private val EMOJI = listOf("\uD83D\uDE00", "\uD83C\uDDEF\uD83C\uDDF5")
    private val WEIGHTS = listOf(400, 500, 600, 700)
    private val CJK = setOf("zh", "ja", "ko")

    fun export(context: Context) {
        val files = runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) shaped(context) else declared()
        }.getOrDefault(emptyList()).distinct().filter { it.isFile && it.canRead() }
        if (files.isEmpty()) return
        runCatching {
            Os.setenv("SLINT_DEFAULT_FONT", files.first().path, true)
            if (files.size > 1) {
                Os.setenv("SLINT_FONT_PATH", files.drop(1).joinToString(":") { it.path }, true)
            }
        }
    }

    @RequiresApi(Build.VERSION_CODES.S)
    private fun shaped(context: Context): List<File> {
        val latin = WEIGHTS.mapNotNull { fontOf(LATIN, it) }.mapNotNull { fileOf(context, it) }
        // The UI is Simplified Chinese, so Han takes zh-Hans glyphs unless the device reads another CJK language.
        val locales = LocaleList.getDefault().takeIf { it.size() > 0 && it[0].language in CJK }
            ?: LocaleList(Locale.SIMPLIFIED_CHINESE)
        val han = fontOf(HAN, 400, locales)?.let { faceOf(context, it) }
        val emoji = EMOJI.mapNotNull { fontOf(it, 400) }.mapNotNull { faceOf(context, it) }
        return latin + listOfNotNull(han) + emoji
    }

    @RequiresApi(Build.VERSION_CODES.S)
    private fun fontOf(text: String, weight: Int, locales: LocaleList? = null): Font? {
        val paint = Paint().apply {
            typeface = Typeface.create(Typeface.DEFAULT, weight, false)
            locales?.let { textLocales = it }
        }
        val glyphs = TextRunShaper.shapeTextRun(text, 0, text.length, 0, text.length, 0f, 0f, false, paint)
        return if (glyphs.glyphCount() > 0) glyphs.getFont(0) else null
    }

    /** Slint chains every face of a collection in file order, so a later face is copied out as a font of its own. */
    @RequiresApi(Build.VERSION_CODES.Q)
    private fun faceOf(context: Context, font: Font): File? {
        if (font.ttcIndex == 0) return fileOf(context, font)
        val source = font.buffer.duplicate().order(ByteOrder.BIG_ENDIAN).apply { rewind() }
        val name = font.file?.nameWithoutExtension ?: "system-${source.remaining()}"
        val out = File(context.noBackupFilesDir, "fonts/$name-${font.ttcIndex}-${source.remaining()}.ttf")
        if (out.isFile && out.length() > 0) return out
        val bytes = extractFace(source, font.ttcIndex) ?: return null
        out.parentFile?.mkdirs()
        val tmp = File(out.path + ".tmp")
        tmp.writeBytes(bytes)
        return out.takeIf { tmp.renameTo(it) }
    }

    /** One face of a TrueType collection as a standalone sfnt: its table directory and the tables it points at. */
    private fun extractFace(src: ByteBuffer, index: Int): ByteArray? {
        if (src.getInt(0) != 0x74746366 || index >= src.getInt(8)) return null
        val dir = src.getInt(12 + index * 4)
        val count = src.getShort(dir + 4).toInt() and 0xffff
        val tables = (0 until count).map { i ->
            val at = dir + 12 + i * 16
            intArrayOf(src.getInt(at), src.getInt(at + 4), src.getInt(at + 8), src.getInt(at + 12))
        }
        val head = 12 + count * 16
        val size = head + tables.sumOf { (it[3] + 3) and 3.inv() }
        val out = ByteBuffer.allocate(size).order(ByteOrder.BIG_ENDIAN)
        for (i in 0 until 12) out.put(i, src.get(dir + i))
        var offset = head
        tables.forEachIndexed { i, (tag, sum, from, length) ->
            val at = 12 + i * 16
            out.putInt(at, tag).putInt(at + 4, sum).putInt(at + 8, offset).putInt(at + 12, length)
            val slice = src.duplicate().apply { position(from); limit(from + length) }
            out.position(offset)
            out.put(slice)
            offset += (length + 3) and 3.inv()
        }
        return out.array()
    }

    @RequiresApi(Build.VERSION_CODES.Q)
    private fun fileOf(context: Context, font: Font): File? {
        font.file?.let { return it }
        val buffer = font.buffer.duplicate().apply { rewind() }
        val out = File(context.noBackupFilesDir, "fonts/system-${font.style.weight}-${buffer.remaining()}.ttf")
        if (out.length() == buffer.remaining().toLong()) return out
        out.parentFile?.mkdirs()
        val bytes = ByteArray(buffer.remaining()).also { buffer.get(it) }
        out.writeBytes(bytes)
        return out
    }

    private fun declared(): List<File> {
        val root = System.getenv("ANDROID_ROOT") ?: "/system"
        val xml = File(root, "etc/fonts.xml").takeIf { it.isFile } ?: return emptyList()
        val files = mutableListOf<Pair<Int, File>>()
        xml.inputStream().use { input ->
            val parser = Xml.newPullParser().apply { setInput(input, null) }
            var inSans = false
            while (parser.next() != XmlPullParser.END_DOCUMENT) {
                if (parser.eventType == XmlPullParser.END_TAG && parser.name == "family" && inSans) break
                if (parser.eventType != XmlPullParser.START_TAG) continue
                when (parser.name) {
                    "family" -> inSans = files.isEmpty() && parser.getAttributeValue(null, "name") == "sans-serif"
                    "font" -> if (inSans && parser.getAttributeValue(null, "style") != "italic") {
                        val weight = parser.getAttributeValue(null, "weight")?.toIntOrNull() ?: 400
                        val name = parser.nextText().trim()
                        if (name.isNotEmpty()) files += weight to File(root, "fonts/$name")
                    }
                }
            }
        }
        val emoji = File(root, "fonts").listFiles { f -> f.name.contains("Emoji") && f.extension == "ttf" }
            ?.sortedBy { it.name }.orEmpty()
        return files.sortedBy { kotlin.math.abs(it.first - 400) }.map { it.second } + emoji
    }
}
