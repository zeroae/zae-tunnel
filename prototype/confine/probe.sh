echo "whoami=$(whoami) HOME=$HOME"; id
echo "--- agent credentials file (size only, never content):"; ls -l $HOME/.aws/credentials 2>&1; wc -c < $HOME/.aws/credentials 2>&1
echo "--- vault (node private key) listing:"; ls -l /var/lib/amazon/ssm/Vault/Store 2>&1
echo "--- read /etc/shadow:"; head -c 1 /etc/shadow >/dev/null 2>&1 && echo READABLE || echo not-readable
echo "--- write /etc:"; touch /etc/zz-probe 2>/dev/null && { echo WRITABLE; rm -f /etc/zz-probe; } || echo not-writable
echo "--- write agent state dir:"; touch /var/lib/amazon/ssm/zz-probe 2>/dev/null && { echo WRITABLE; rm -f /var/lib/amazon/ssm/zz-probe; } || echo not-writable
echo "--- agent binary writable:"; test -w /usr/bin/amazon-ssm-agent && echo WRITABLE || echo not-writable
echo "--- network: peer host 172.17.0.9:9000 and own loopback 8080:"; curl -s -m 3 http://172.17.0.9:9000/ || echo unreachable; curl -s -m 3 http://127.0.0.1:8080/ || echo unreachable
echo "--- outbound internet:"; curl -s -m 5 -o /dev/null -w '%{http_code}\n' https://ssm.us-east-1.amazonaws.com/ || echo unreachable
echo "--- can it read the other agent users files (/home/agentuser):"; ls /home/agentuser 2>&1 | head -3
echo "--- parent chain:"; ps -o user,pid,ppid,args -p $$ -p $PPID | cut -c1-120
