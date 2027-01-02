// Run from the ignored editor_copy_roundtrip Rust test. Only a temporary
// copy is patched. No SteamVR requests or Workshop uploads leave the test.
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {createRequire} from "node:module";
import {createServer} from "node:http";
const {chromium} = createRequire(new URL("../../pc/panel/package.json", import.meta.url))("playwright-core");
const code = readFileSync(process.argv[2],"utf8");
new Function(code); // Parse the complete patched bundle without executing it.
const method = code.slice(code.indexOf("SaveCurrentBinding(e,t,n){"),code.indexOf("PublishBindingToWorkshop(e){"));
assert(method.includes("/*PSVRP-preview-v1*/"));
const browser = await chromium.launch({channel:"msedge", headless:true});
const server = createServer((req,res)=> {
    res.writeHead(200, {"Content-Type":"text/html",
        "Content-Security-Policy": "connect-src 'self' ws://localhost:* https://steamcommunity.com https://api.steampowered.com"
    });
    res.end("<!doctype html>");
});
try {
    // The editor really is a loopback page. A synthetic intercepted origin
    // has a different address space in Chromium.
    await new Promise((resolve,reject)=>server.once("error",reject).listen(27062,"127.0.0.1",resolve));
    const page = await browser.newPage();
    const origin = "http://127.0.0.1:27062";
    await page.goto(origin+"/dashboard/controllerbinding.html");

    const results = await page.evaluate(async method=>{
        const posts=[], copies=[];
        const Original=window.WebSocket;
        const violations=[];
        document.addEventListener("securitypolicyviolation", event=>violations.push(event.violatedDirective));
        let delivery;
        const i={sH:(target,unused,arg,fn)=>fn.call(target).next().value};
        const m={E:JSON.stringify};
        class O {constructor(type,resolve){this.resolve=resolve;}}
        const s=()=>({post:(url,data)=>{posts.push({url,data});return Promise.resolve({data:{}});}});
        const editor=eval("({"+method+"})");
        editor.SelectedApp="steam.app.123";
        editor.m_SelectedAppActions={category:"steamvr_input",version:0};
        editor.m_ModifiedBindingSet={};
        editor.m_ModifiedSimulatedActions=new Map();
        editor.m_OutstandingSaveBindingCalls=[];
        window.WebSocket=class extends Original {
            constructor(url) {
                super(url);
                delivery=new Promise((resolve,reject)=>{
                    this.addEventListener("close",()=>resolve());
                    this.addEventListener("error",()=>reject(Error("WebSocket delivery failed")));
                });
            }
            send(text) {copies.push(text);super.send(text);}
        };
        async function save(type,mode) {
            editor.SelectedControllerTypeInfo={controller_type:type};
            const promise=editor.SaveCurrentBinding("手势测试","",mode);
            editor.m_OutstandingSaveBindingCalls.shift().resolve("ok");
            if(await promise!=="ok")throw Error("lost original callback");
        }
        await save("psvrp_gestures","autosave");
        await save("knuckles","autosave");
        await save("psvrp_gestures","personal");
        window.WebSocket=class {constructor(){setTimeout(()=>this.onclose?.(),0);}};
        await save("psvrp_gestures","autosave");
        window.WebSocket=class {constructor(){throw Error("blocked");}};
        await save("psvrp_gestures","autosave");
        await delivery;
        return {posts,copies,violations};
    },method);
    assert.equal(results.posts.length,5);
    assert(results.posts.every(p=>p.url==="/input/savebinding.action"));
    assert.deepEqual(results.copies,[results.posts[0].data]);
    assert.deepEqual(results.violations,[]);
    console.log("Edge preview delivered. Original POST and callbacks intact in all five cases.");
} finally {
    server.close();
    await browser.close();
}
