package org.centraid.android.autofill

import android.app.assist.AssistStructure
import android.os.Build
import android.text.InputType
import android.view.View
import android.view.autofill.AutofillId
import androidx.annotation.RequiresApi
import centraid.core.v1.LockerFillBox

/** One box of the page as the system describes it, with the site its frame belongs to. */
internal class PageBox(
    val id: AutofillId?,
    val domain: String? = null,
    val scheme: String? = null,
    val hints: List<String> = emptyList(),
    val html: Map<String, String> = emptyMap(),
    val inputType: Int = 0,
    /** What the page calls the box: its id, its name and its hint. */
    val words: String = "",
    val focused: Boolean = false,
    val text: String = "",
)

/** A box Locker can fill or keep. [isNew] is a password being chosen, which nothing is filled into. */
internal class LoginBox(val box: PageBox, val kind: LockerFillBox, val isNew: Boolean = false)

/** The login boxes of one site, and the app they are in. */
internal class LoginPage(val app: String, val boxes: List<LoginBox>) {
    val domain: String? get() = boxes.firstOrNull()?.box?.domain
    val scheme: String? get() = boxes.firstOrNull()?.box?.scheme

    val fillable: List<LoginBox> get() = boxes.filter { !it.isNew && it.box.id != null }

    /** The page's address, or nothing when the boxes are the app's own. */
    val address: String
        get() = domain?.let { name -> scheme?.let { "$it://$name" } ?: name }.orEmpty()

    /** What was typed: the last password, and the name it goes with. */
    fun typed(kind: LockerFillBox): String =
        boxes.filter { it.kind == kind && it.box.text.isNotEmpty() }.let { typed ->
            typed.lastOrNull { it.isNew } ?: typed.lastOrNull()
        }?.box?.text.orEmpty()

    companion object {
        /**
         * The boxes that stand together with the one the member is in. A frame of another site keeps its own:
         * a password never goes to a site beside the one that is named.
         */
        fun of(app: String, page: List<PageBox>): LoginPage {
            val found = page.mapIndexedNotNull { at, box -> kindOf(box)?.let { at to it } }.toMap(LinkedHashMap())
            val passwords = found.filterValues { it.kind == LockerFillBox.LOCKER_FILL_BOX_PASSWORD }.keys
            if (passwords.isEmpty()) {
                found.entries.removeAll { (_, login) -> login.kind == LockerFillBox.LOCKER_FILL_BOX_USERNAME && !saysSo(login.box) }
            } else if (found.values.none { it.kind == LockerFillBox.LOCKER_FILL_BOX_USERNAME }) {
                val before = page.subList(0, passwords.first()).indexOfLast {
                    it.domain == page[passwords.first()].domain && isPlainText(it)
                }
                if (before >= 0) found[before] = LoginBox(page[before], LockerFillBox.LOCKER_FILL_BOX_USERNAME)
            }
            val boxes = found.toSortedMap().values.toList()
            val lead = boxes.firstOrNull { it.box.focused } ?: boxes.firstOrNull()
            return LoginPage(app, boxes.filter { it.box.domain == lead?.box?.domain })
        }

        private fun kindOf(box: PageBox): LoginBox? {
            val said = (box.hints + box.html["autocomplete"].orEmpty().split(' ')).firstNotNullOfOrNull(::hinted)
            if (said != null) return LoginBox(box, said.first, said.second)
            val kind = when {
                box.html["type"] == "password" || isPassword(box.inputType) -> LockerFillBox.LOCKER_FILL_BOX_PASSWORD
                box.html["type"] in listOf("hidden", "submit", "checkbox", "radio", "button", "search") -> null
                CODE_WORDS.any { it in box.words } -> LockerFillBox.LOCKER_FILL_BOX_CODE
                "password" in box.words && isPlainText(box) -> LockerFillBox.LOCKER_FILL_BOX_PASSWORD
                box.html["type"] == "email" || isEmail(box.inputType) -> LockerFillBox.LOCKER_FILL_BOX_USERNAME
                NAME_WORDS.any { it in box.words } && isPlainText(box) -> LockerFillBox.LOCKER_FILL_BOX_USERNAME
                else -> null
            }
            return kind?.let { LoginBox(box, it, isNew = it == LockerFillBox.LOCKER_FILL_BOX_PASSWORD && isNew(box)) }
        }

        /** What a page or an app says a box is for, in the words Android and the web have for it. */
        private fun hinted(word: String): Pair<LockerFillBox, Boolean>? = when (word) {
            "password", "current-password" -> LockerFillBox.LOCKER_FILL_BOX_PASSWORD to false
            "newpassword", "new-password" -> LockerFillBox.LOCKER_FILL_BOX_PASSWORD to true
            "username", "newusername" -> LockerFillBox.LOCKER_FILL_BOX_USERNAME to false
            "emailaddress", "email" -> LockerFillBox.LOCKER_FILL_BOX_USERNAME to false
            "2faappotpcode", "one-time-code" -> LockerFillBox.LOCKER_FILL_BOX_CODE to false
            else -> null
        }

        /** A name box alone is a login only when the page says so: many pages ask for an email. */
        private fun saysSo(box: PageBox) =
            (box.hints + box.html["autocomplete"].orEmpty().split(' ')).any { it == "username" || it == "webauthn" }

        private fun isNew(box: PageBox) = NEW_WORDS.any { it in box.words }

        private fun isPlainText(box: PageBox): Boolean = when (box.html["type"]) {
            null -> box.inputType and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_TEXT
            "text", "email", "tel", "" -> true
            else -> false
        }

        private fun isPassword(type: Int): Boolean = when (type and InputType.TYPE_MASK_CLASS) {
            InputType.TYPE_CLASS_TEXT -> type and InputType.TYPE_MASK_VARIATION in listOf(
                InputType.TYPE_TEXT_VARIATION_PASSWORD,
                InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD,
                InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD,
            )
            InputType.TYPE_CLASS_NUMBER ->
                type and InputType.TYPE_MASK_VARIATION == InputType.TYPE_NUMBER_VARIATION_PASSWORD
            else -> false
        }

        private fun isEmail(type: Int): Boolean =
            type and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_TEXT &&
                type and InputType.TYPE_MASK_VARIATION in listOf(
                    InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS,
                    InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS,
                )

        private val CODE_WORDS = listOf("totp", "otp", "2fa", "one-time", "verification_code", "verificationcode")
        private val NAME_WORDS = listOf("username", "userid", "user_id", "login", "email")
        private val NEW_WORDS = listOf("newpassword", "new_password", "new-password", "confirmpassword", "confirm_password")
    }
}

/** What the system says of the page, read once and at most [MOST_NODES] views deep into it. */
@RequiresApi(Build.VERSION_CODES.O)
internal fun loginPage(structure: AssistStructure): LoginPage {
    val page = mutableListOf<PageBox>()
    var left = MOST_NODES
    fun visit(node: AssistStructure.ViewNode, domain: String?, scheme: String?) {
        if (left-- <= 0) return
        val own = node.webDomain?.trim()?.takeIf(String::isNotEmpty)
        val here = own ?: domain
        val how = if (own == null) scheme else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) node.webScheme else null
        if (node.autofillType == View.AUTOFILL_TYPE_TEXT && node.visibility == View.VISIBLE) {
            val html = node.htmlInfo?.attributes.orEmpty()
                .associate { it.first.orEmpty().lowercase() to it.second.orEmpty().lowercase() }
            page += PageBox(
                id = node.autofillId,
                domain = here,
                scheme = how,
                hints = node.autofillHints.orEmpty().map { it.trim().lowercase() },
                html = html,
                inputType = node.inputType,
                words = listOfNotNull(node.idEntry, node.hint, html["name"], html["id"]).joinToString(" ").lowercase(),
                focused = node.isFocused,
                text = node.autofillValue?.takeIf { it.isText }?.textValue?.toString().orEmpty(),
            )
        }
        for (at in 0 until node.childCount) visit(node.getChildAt(at), here, how)
    }
    for (at in 0 until structure.windowNodeCount) visit(structure.getWindowNodeAt(at).rootViewNode, null, null)
    return LoginPage.of(structure.activityComponent.packageName, page)
}

private const val MOST_NODES = 4096
