package io.azet.pass

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

/** Have I Been Pwned range API (k-anonymity): only the first 5 hex characters of SHA-1(password) leave the phone. */
object Leaks {
    suspend fun count(password: String): Int? = withContext(Dispatchers.IO) {
        val hash = MessageDigest.getInstance("SHA-1").digest(password.toByteArray()).joinToString("") { "%02X".format(it) }
        runCatching {
            val c = URL("https://api.pwnedpasswords.com/range/${hash.take(5)}").openConnection() as HttpURLConnection
            c.connectTimeout = 10_000; c.readTimeout = 10_000
            c.setRequestProperty("Add-Padding", "true")
            c.inputStream.bufferedReader().use { find(it.readText(), hash) }
        }.getOrNull()
    }
    fun find(body: String, hash: String): Int =
        body.lineSequence().firstOrNull { it.startsWith(hash.drop(5)) }?.substringAfter(':')?.trim()?.toIntOrNull() ?: 0
}
