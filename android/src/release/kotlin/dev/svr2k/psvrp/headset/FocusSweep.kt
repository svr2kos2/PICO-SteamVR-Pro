package dev.svr2k.psvrp.headset

import dev.svr2k.psvrp.headset.protocol.Gaze
import dev.svr2k.psvrp.headset.protocol.Pose

internal fun StreamActivity.createFocusSweep(): ((Pose) -> Gaze?)? = null
