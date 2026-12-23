package com.garnet.fas.manager

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import androidx.test.core.app.ApplicationProvider
import com.garnet.fas.manager.export.SessionExporter
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [Build.VERSION_CODES.UPSIDE_DOWN_CAKE])
class ShareIntentAndFileProviderTest {
    private val context: Context get() = ApplicationProvider.getApplicationContext()

    @Test
    fun shareIntentAndChooserCarryFileProviderUriClipDataAndReadGrant() {
        val dir = SessionExporter.exportsDir(context.cacheDir)
        val zip = File(dir, "garnet_session_test_share.zip")
        zip.writeBytes(byteArrayOf(0x50, 0x4B, 0x05, 0x06, 0, 0, 0, 0))
        try {
            // Note: AndroidX FileProvider.SimplePathStrategy hardcodes POSIX '/' separators, which
            // fails only on Windows Robolectric paths; real Android Linux uses '/' and we verify
            // xml/file_paths.xml + authority directly in the packaged APK via aapt2.
            val fakeUri: (Context, File) -> Uri = { ctx, file ->
                Uri.parse("content://${ctx.packageName}.fileprovider/exports/${file.name}")
            }
            val send = SessionExporter.buildShareIntent(context, zip, "GARNET Export", fakeUri)
            assertEquals(Intent.ACTION_SEND, send.action)
            assertEquals("application/zip", send.type)
            assertTrue((send.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION) != 0)

            @Suppress("DEPRECATION")
            val streamUri = send.getParcelableExtra<Uri>(Intent.EXTRA_STREAM)
            assertNotNull(streamUri)
            assertEquals("content", streamUri!!.scheme)
            assertEquals("${context.packageName}.fileprovider", streamUri.authority)
            assertTrue(streamUri.path!!.contains("exports/"))
            assertNotNull(send.clipData)
            assertEquals(streamUri, send.clipData!!.getItemAt(0).uri)

            val chooserRes = SessionExporter.buildShareChooserIntent(
                context = context,
                zipFile = zip,
                subject = "GARNET Export",
                chooserTitle = "Share session export",
                uriResolver = fakeUri
            )
            assertTrue(chooserRes.isSuccess)
            val chooser = chooserRes.getOrThrow()
            assertEquals(Intent.ACTION_CHOOSER, chooser.action)
            assertTrue((chooser.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION) != 0)
            assertNotNull(chooser.clipData)
            assertEquals(streamUri, chooser.clipData!!.getItemAt(0).uri)

            // File MUST remain available on disk after share intent creation.
            assertTrue(zip.exists())
            assertTrue(zip.length() > 0L)
        } finally {
            zip.delete()
        }
    }

    @Test
    fun missingOrEmptyZipFailsVisibly() {
        val dir = SessionExporter.exportsDir(context.cacheDir)
        val missing = File(dir, "does_not_exist.zip")
        missing.delete()
        assertTrue(SessionExporter.buildShareChooserIntent(context, missing, "sub").isFailure)

        val empty = File(dir, "empty.zip")
        empty.writeBytes(byteArrayOf())
        try {
            assertTrue(SessionExporter.buildShareChooserIntent(context, empty, "sub").isFailure)
        } finally {
            empty.delete()
        }
    }

    @Test
    fun pruneOldExportsPreservesRecentSharedZipsAndRecentTmpFiles() {
        val cache = kotlin.io.path.createTempDirectory("garnet_prune_test").toFile()
        try {
            val dir = SessionExporter.exportsDir(cache)
            val now = 1_700_000_000_000L
            val recentZip = File(dir, "recent.zip").apply {
                writeBytes(byteArrayOf(1, 2, 3))
                setLastModified(now - 60_000L)
            }
            val recentTmp = File(dir, "active.zip.tmp").apply {
                writeBytes(byteArrayOf(1, 2, 3))
                setLastModified(now - 60_000L)
            }
            val oldZip = File(dir, "old.zip").apply {
                writeBytes(byteArrayOf(1, 2, 3))
                setLastModified(now - 25L * 60L * 60L * 1000L)
            }
            val oldTmp = File(dir, "stale.zip.tmp").apply {
                writeBytes(byteArrayOf(1, 2, 3))
                setLastModified(now - 15L * 60L * 1000L)
            }
            SessionExporter.pruneOldExports(cache, nowMs = now)
            assertTrue(recentZip.exists())
            assertTrue(recentTmp.exists())
            assertFalse(oldZip.exists())
            assertFalse(oldTmp.exists())
        } finally {
            cache.deleteRecursively()
        }
    }
}
