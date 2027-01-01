package moe.svr.psvrp.headset

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

internal fun editAddress(field: TextFieldValue, key: Char): TextFieldValue {
    val selection = field.selection
    val erase = key == '<'
    val start = if (erase && selection.collapsed) (selection.min - 1).coerceAtLeast(0) else selection.min
    val insert = if (erase) "" else key.toString()
    return TextFieldValue(field.text.replaceRange(start, selection.max, insert), TextRange(start + insert.length))
}

@Composable
internal fun AddressPad(
    window: MainActivity, host: TextFieldValue, port: TextFieldValue,
    setHost: (TextFieldValue) -> Unit, setPort: (TextFieldValue) -> Unit,
) {
    var editingPort by rememberSaveable { mutableStateOf(false) }
    val addressFocus = remember { FocusRequester() }
    val portFocus = remember { FocusRequester() }
    LaunchedEffect(Unit) { (if (editingPort) portFocus else addressFocus).requestFocus() }

    fun update(value: TextFieldValue, forPort: Boolean) {
        if (value.text.length > (if (forPort) 5 else 15) ||
            value.text.any { it !in '0'..'9' && (forPort || it != '.') }) return
        if (value.text != (if (forPort) port.text else host.text)) window.failure = null
        if (forPort) setPort(value) else setHost(value)
    }
    fun connect() {
        val number = port.text.toIntOrNull()
        if (number == null || number !in 1..65535) {
            portFocus.requestFocus()
            window.failure = window.getString(R.string.bad_address)
        } else {
            window.launchStream(host.text, number)
            if (window.failure != null) addressFocus.requestFocus()
        }
    }

    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(24.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            for (isPort in listOf(false, true)) {
                val label = stringResource(if (isPort) R.string.port else R.string.pc_address)
                Note(label)
                BasicTextField(
                    value = if (isPort) port else host, onValueChange = { update(it, isPort) },
                    singleLine = true, textStyle = TextStyle(color = Ink, fontSize = 21.sp),
                    cursorBrush = SolidColor(Accent),
                    keyboardOptions = KeyboardOptions(
                        keyboardType = if (isPort) KeyboardType.Number else KeyboardType.Uri,
                        imeAction = if (isPort) ImeAction.Done else ImeAction.Next,
                        showKeyboardOnFocus = false,
                    ),
                    keyboardActions = KeyboardActions(onNext = { portFocus.requestFocus() }, onDone = { connect() }),
                    modifier = Modifier.fillMaxWidth().height(56.dp).spatialTarget()
                        .background(Color(0xFF182131))
                        .border(2.dp, if (editingPort == isPort) Accent else Color(0xFF394D6A), Corners)
                        .semantics { contentDescription = label }
                        .focusRequester(if (isPort) portFocus else addressFocus)
                        .onFocusChanged {
                            if (it.isFocused) {
                                if (isPort && !editingPort) setPort(port.copy(selection = TextRange(0, port.text.length)))
                                editingPort = isPort
                            }
                        },
                ) { edit ->
                    Box(Modifier.padding(horizontal = 12.dp), contentAlignment = Alignment.CenterStart) {
                        if (!isPort && host.text.isEmpty()) Label(stringResource(R.string.address_hint), Muted, size = 20)
                        edit()
                    }
                }
            }
            Spacer(Modifier.height(4.dp))
            Action(Modifier.fillMaxWidth(), primary = true, onClick = ::connect) { Label(stringResource(R.string.connect), it) }
        }
        Column(Modifier.weight(1.1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (keys in listOf("123", "456", "789", ".0<")) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (key in keys) {
                        Action(Modifier.weight(1f), enabled = key != '.' || !editingPort,
                            description = when (key) {
                                '<' -> stringResource(R.string.erase)
                                '.' -> stringResource(R.string.dot)
                                else -> null
                            }, onClick = {
                                update(editAddress(if (editingPort) port else host, key), editingPort)
                            }) {
                            if (key == '<') Glyph(R.drawable.ic_erase) else Label(key.toString(), size = 22)
                        }
                    }
                }
            }
        }
    }
    Note(stringResource(R.string.explain))
}
