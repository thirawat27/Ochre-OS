# run.sh real|slow name iso disk ; two at a time
m=$1; shift
one(){ case $1 in a) x="--iso inst --disk empty.qcow2";; b) x="--disk setup.qcow2";; k) x="--iso text";; *) x="";; esac; [ $m = real ] && x="$x --real"; python drive5.py f/$1.txt $x -t 500 > f/$1.log 2>&1; }
export -f one; export m
printf '%s\n' "$@" | xargs -P 2 -I{} bash -c 'one {}'
