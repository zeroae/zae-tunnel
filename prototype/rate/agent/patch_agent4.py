# Fourth patch: the stalls were a deadlock of the single loop (blocked in a socket write while nobody read the acknowledgements).
# The websocket is split; a writer task owns the sink.
p='agent/src/mgs.rs'; s=open(p).read()
def rep(a,b):
    global s
    assert s.count(a)==1,(a,s.count(a)); s=s.replace(a,b)
rep('    println!("[{sid}] -> OpenDataChannel sent");\n','    println!("[{sid}] -> OpenDataChannel sent");\n    let (mut ws_sink, mut ws_stream) = ws.split();\n    let (wtx, mut wrx) = mpsc::unbounded_channel::<Vec<Message>>();\n    tokio::spawn(async move { while let Some(batch) = wrx.recv().await { for m in batch { if ws_sink.feed(m).await.is_err() { return } } if ws_sink.flush().await.is_err() { return } } });\n')
rep("if !out.ws_tx.is_empty() { for f in out.ws_tx.drain(..) { ws.feed(Message::Binary(f)).await.map_err(|e| e.to_string())?; } ws.flush().await.map_err(|e| e.to_string())?; }","if !out.ws_tx.is_empty() { let b: Vec<Message> = out.ws_tx.drain(..).map(Message::Binary).collect(); wtx.send(b).map_err(|e| e.to_string())?; }")
# only inside data_channel: pings and next()
a=s.index("async fn data_channel"); b=s.index("fn frame(cmd")
body=s[a:b]
body=body.replace("_ = ping.tick() => { ws.send(Message::Ping(vec![])).await.map_err(|e| e.to_string())?; }","_ = ping.tick() => { wtx.send(vec![Message::Ping(vec![])]).map_err(|e| e.to_string())?; }")
body=body.replace("m = ws.next() => {","m = ws_stream.next() => {").replace("match ws.next().now_or_never()","match ws_stream.next().now_or_never()")
s=s[:a]+body+s[b:]
open(p,'w').write(s)
