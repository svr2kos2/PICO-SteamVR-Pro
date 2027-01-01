import assert from "node:assert/strict";
import test from "node:test";
import { handStatus, faceSummary, gestureStatus, keys } from "../src/inputStatus.ts";

test("fused physical input takes precedence over visible hands and has separate pose validity", () => {
  const stream = { hands_enabled: true, hands_active: [true, true] };
  const input = { fusion_sources: [1, 4], controller_buttons: [5, 6] };
  assert.equal(handStatus(stream, input, 0).buttons, null);
  assert.deepEqual(handStatus(stream, input, 1), {
    physical: true, tracked: false, label: "手柄 · 位姿无效", buttons: ["B", "扳机"],
  });
  assert.equal(handStatus(stream, { ...input, fusion_sources: [3, 0] }, 0).tracked, false);
  assert.deepEqual(keys(5, true), ["AI", "音量 +"]);
  assert.deepEqual(keys(0), []);
  assert.equal(keys(null), null);
});

test("only the active avatar parameter route shows its writable parameter count", () => {
  const state = { settings: {output:"vrchat"}, state:"tracking", parameter_count:82 };
  assert.equal(faceSummary({...state, route:"parameters"}), "v2 · 82 个参数");
  assert.equal(faceSummary({...state, route:"native"}), "原生 · 102 通道");
  assert.equal(faceSummary({...state, route:"external"}), "转发至 VRCFT");
  assert.equal(faceSummary({...state, route:"parameters", state:"lost"}), "追踪中断");
});

test("gesture pulses are not held and continuous pinch strength is not a gesture", () => {
  const gestures = { modules: [{ id:"psvrp.index", builtin:true, enabled:true, outputs:[
    { kind:"button", id:"pinch", name:"右手食指捏合" }, { kind:"trigger", name:"右手食指力度" },
    { kind:"button", id:"left_pinch", name:"左手食指捏合" },
  ] }] };
  const input = { gestures:[["psvrp.index", 3, 4]] };
  assert.deepEqual(gestureStatus(gestures, input), [
    { id:"psvrp.index:0", side:1, label:"食指捏合", released:false },
    { id:"psvrp.index:2", side:0, label:"食指捏合", released:true },
  ]);
  input.gestures = [["psvrp.index", 4, 1]];
  assert.deepEqual(gestureStatus(gestures, input).map(g => [g.side, g.released]), [[1,true],[0,false]]);
  gestures.modules[0].enabled = false;
  assert.deepEqual(gestureStatus(gestures, input), []);
});
