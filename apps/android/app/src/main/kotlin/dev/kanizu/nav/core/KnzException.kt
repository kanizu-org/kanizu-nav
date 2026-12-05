package dev.kanizu.nav.core

import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/**
 * A call into knz-ffi that returned KNZ_ERROR (1) or KNZ_PANIC (2), with the
 * library's `{"code", "message"}` error object. Thrown from JNI: the
 * constructor's (Int, ByteArray) signature is part of the glue's contract.
 */
class KnzException(val status: Int, json: ByteArray) : RuntimeException(describe(status, json)) {
    val code: String = field(json, "code") ?: if (status == PANIC) "panic" else "unknown"

    companion object {
        const val ERROR = 1
        const val PANIC = 2

        private fun field(json: ByteArray, key: String): String? = runCatching {
            KnzJson.parseToJsonElement(json.decodeToString()).jsonObject[key]?.jsonPrimitive?.content
        }.getOrNull()

        private fun describe(status: Int, json: ByteArray): String {
            val code = field(json, "code") ?: "status $status"
            return "$code: ${field(json, "message") ?: json.decodeToString()}"
        }
    }
}
