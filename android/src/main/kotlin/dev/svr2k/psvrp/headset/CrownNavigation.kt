package dev.svr2k.psvrp.headset

import android.app.Activity
import android.util.Log
import android.view.WindowManager

/** PICO dispatches an independent system gesture in addition to Android's ordinary key events. */
internal class CrownNavigation(private val activity: Activity) {
    var active = false
        private set
    private var unsupported = false
    val available get() = !unsupported

    fun update(enable: Boolean) {
        if (active == enable || unsupported) return
        var writing = false
        try {
            val params = activity.window.attributes
            val api = Class.forName("android.view.SpaceWindowManager")
            val type = Class.forName("android.view.ISpaceWindowAttributes")
            val space = api.getMethod("getSpaceWindowAttributes", WindowManager.LayoutParams::class.java)
                .invoke(null, params)
            check(type.getMethod("getFlagSpaceHeadMountNav").invoke(null) == NAVIGATION)
            val read = type.getMethod("getSpaceWindowFlags")
            val flags = changed(read.invoke(space) as Int, enable)
            val write = type.getMethod("setSpaceWindowFlags", Int::class.javaPrimitiveType)
            writing = true
            write.invoke(space, flags)
            activity.window.attributes = params
            check(read.invoke(space) == flags)
            active = enable
        } catch (error: Exception) {
            unavailable(writing, error)
        } catch (error: LinkageError) {
            unavailable(writing, error)
        }
    }

    private fun unavailable(writing: Boolean, error: Throwable) {
        unsupported = true
        Log.w(TAG, "Window crown navigation unavailable", error)
        // A missing API on older firmware leaves video and ordinary input working.
        // If a partial write may have trapped Home, destroy this window to release it.
        if ((writing || active) && !activity.isFinishing && !activity.isDestroyed) activity.finish()
        active = false
    }

    companion object {
        private const val NAVIGATION = 0x1000
        fun changed(flags: Int, enable: Boolean): Int {
            check(!enable || flags and NAVIGATION == 0) // Never claim another policy's flag.
            return if (enable) flags or NAVIGATION else flags and NAVIGATION.inv()
        }
    }
}
