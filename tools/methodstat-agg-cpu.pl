my ($frames,$n)=(0,0); my (%w,%c,%sw,%sc,%ow,%oc,%osw,%osc); my $fr=0; my $use=0; my $cur;
while(<>){
  if(/\((\d+) frames, outermost calls only\): (\d+) calls/){ $fr=$1; $use=($2>=12000 && $fr>=10)?1:0; $n++ if $use; $frames+=$fr if $use; $cur=undef; }
  elsif($use && /methodstat: (.+?): (\d+) calls, ([\d.]+) ms \(/){ $cur=$1; $w{$cur}+=$3*$fr; }
  elsif($use && $cur && /all its calls: ([\d.]+) ms, on the CPU ([\d.]+) ms; the slow ones: ([\d.]+) ms, on the CPU ([\d.]+) ms/){
    $ow{$cur}+=$1*$fr; $oc{$cur}+=$2*$fr; $osw{$cur}+=$3*$fr; $osc{$cur}+=$4*$fr; }
}
printf "reports=%d frames=%d\n",$n,$frames;
printf "%-34s %8s %8s %8s | %9s %9s %9s\n","row(outermost)","wall","cpu","off","slowwall","slowcpu","slowoff";
for my $k (sort {$ow{$b}<=>$ow{$a}} keys %ow){ next if $ow{$k}/$frames<1; printf "%-34s %8.1f %8.1f %8.1f | %9.1f %9.1f %9.1f\n",$k,$ow{$k}/$frames,$oc{$k}/$frames,($ow{$k}-$oc{$k})/$frames,$osw{$k}/$frames,$osc{$k}/$frames,($osw{$k}-$osc{$k})/$frames; }
