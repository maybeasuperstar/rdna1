my ($frames,$tc,$tm,$n)=(0,0,0,0); my (%c,%m,%sc,%sm,%mx); my $fr=0; my $use=0;
while(<>){
  if(/\((\d+) frames, outermost calls only\): (\d+) calls, ([\d.]+) ms/){
    $fr=$1; my($calls,$ms)=($2,$3); $use=($calls>=12000 && $fr>=10)?1:0;
    if($use){$frames+=$fr;$tc+=$calls*$fr;$tm+=$ms*$fr;$n++}
  } elsif($use && /methodstat: (.+?): (\d+) calls, ([\d.]+) ms \(([\d.]+) us each, longest (\d+) us\); 50 us or more: ([\d.]+) calls, ([\d.]+) ms/){
    my $k=$1; $c{$k}+=$2*$fr;$m{$k}+=$3*$fr;$sc{$k}+=$6*$fr;$sm{$k}+=$7*$fr;$mx{$k}=$5 if $5>$mx{$k};
  }
}
printf "reports=%d frames=%d outer calls/frame=%.0f ms/frame=%.1f\n",$n,$frames,$tc/$frames,$tm/$frames;
for my $k (sort {$m{$b}<=>$m{$a}} keys %m){ printf "%-40s %6.0f calls %7.2f ms %6.1f us  slow %6.1f calls %7.2f ms\n",$k,$c{$k}/$frames,$m{$k}/$frames,$m{$k}*1000/$c{$k},$sc{$k}/$frames,$sm{$k}/$frames; }
