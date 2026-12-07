package com.asterxsk.hush

import org.junit.Assert.*
import org.junit.Test
import java.io.File

class HushUpdaterTest {
    @Test fun comparesSemanticVersionsProperly() {
        assertTrue(isNewerVersion("0.1.4", "0.1.3"))
        assertTrue(isNewerVersion("0.10.0", "0.9.9"))
        assertTrue(isNewerVersion("v1.0.0", "0.9.9"))
        assertFalse(isNewerVersion("0.1.3", "0.1.3"))
        assertFalse(isNewerVersion("0.1.2", "0.1.3"))
    }

    @Test fun parsesGithubReleasesJsonAndExtractsApkDigest() {
        val json = """
            [
              {
                "tag_name": "v0.1.3",
                "draft": false,
                "prerelease": false,
                "published_at": "2026-12-07T14:00:00Z",
                "body": "## What's New\n- Minimal overlay defaults",
                "assets": [
                  {
                    "name": "Hush-Setup-0.1.3.exe",
                    "size": 1000,
                    "browser_download_url": "https://example.com/setup.exe"
                  },
                  {
                    "name": "Hush-0.1.3-android.apk",
                    "size": 25000000,
                    "digest": "sha256:abcdef0123456789",
                    "browser_download_url": "https://example.com/Hush-0.1.3-android.apk"
                  }
                ]
              },
              {
                "tag_name": "v0.1.4",
                "draft": false,
                "prerelease": false,
                "published_at": "2026-12-08T14:00:00Z",
                "body": "WhatsApp fix & updater",
                "assets": [
                  {
                    "name": "Hush-0.1.4-android.apk",
                    "size": 26000000,
                    "browser_download_url": "https://example.com/Hush-0.1.4-android.apk"
                  }
                ]
              },
              {
                "tag_name": "v0.2.0-beta.1",
                "draft": false,
                "prerelease": true,
                "assets": []
              }
            ]
        """.trimIndent()

        val releases = parseGithubReleasesJson(json)
        assertEquals(2, releases.size)
        assertEquals("0.1.4", releases[0].version)
        assertEquals("https://example.com/Hush-0.1.4-android.apk", releases[0].apkUrl)
        assertEquals(26000000L, releases[0].apkBytes)
        assertNull(releases[0].sha256)

        assertEquals("0.1.3", releases[1].version)
        assertEquals("abcdef0123456789", releases[1].sha256)
    }

    @Test fun parsesAtomFallbackReleases() {
        val xml = """
            <feed>
              <entry>
                <link rel="alternate" type="text/html" href="https://github.com/asterxsk/hush/releases/tag/v0.1.4"/>
                <updated>2026-12-08T14:00:00Z</updated>
                <content type="html">&lt;p&gt;Fix WhatsApp &amp;amp; add updater&lt;/p&gt;</content>
              </entry>
            </feed>
        """.trimIndent()
        val releases = parseAtomReleases(xml)
        assertEquals(1, releases.size)
        assertEquals("0.1.4", releases[0].version)
        assertEquals(
            "https://github.com/asterxsk/hush/releases/download/v0.1.4/Hush-0.1.4-android.apk",
            releases[0].apkUrl,
        )
        assertTrue(releases[0].notes.contains("Fix WhatsApp"))
    }

    @Test fun validatesZipStructureForApkSanityCheck() {
        val valid = File.createTempFile("hush-valid", ".apk")
        val truncated = File.createTempFile("hush-truncated", ".apk")
        try {
            val bytes = ByteArray(100)
            bytes[0] = 0x50
            bytes[1] = 0x4B
            bytes[70] = 0x50
            bytes[71] = 0x4B
            bytes[72] = 0x05
            bytes[73] = 0x06
            valid.writeBytes(bytes)
            assertTrue(looksLikeApk(valid))

            truncated.writeBytes(ByteArray(100) { if (it == 0) 0x50 else if (it == 1) 0x4B else 0 })
            assertFalse(looksLikeApk(truncated))
        } finally {
            valid.delete()
            truncated.delete()
        }
    }
}
