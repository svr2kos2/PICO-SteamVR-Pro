package moe.svr.psvrp.headset

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import org.junit.Assert.assertEquals
import org.junit.Test

class AddressPadTest {
    @Test fun replacesSelectedPortAndMovesCaret() {
        val port = TextFieldValue("9944", TextRange(4, 0))
        assertEquals(TextFieldValue("8", TextRange(1)), editAddress(port, '8'))
    }

    @Test fun editingInMiddlePreservesSuffix() {
        val address = TextFieldValue("192168.0.1", TextRange(3))
        val withDot = editAddress(address, '.')
        assertEquals(TextFieldValue("192.168.0.1", TextRange(4)), withDot)
        assertEquals(address, editAddress(withDot, '<'))
    }

    @Test fun eraseAtStartIsSafeAndSelectionDeletesOnlySelectedText() {
        val field = TextFieldValue("192.168", TextRange(0))
        assertEquals(field, editAddress(field, '<'))
        assertEquals(TextFieldValue("192.", TextRange(4)),
            editAddress(field.copy(selection = TextRange(4, 7)), '<'))
    }
}
