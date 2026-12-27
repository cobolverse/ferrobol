;; The run-time routines a compiled program may need, in WebAssembly text
;; with folded expressions. asm.rs assembles them when a program is
;; compiled and links in only the ones the program reaches, so a program
;; pays for what it uses.
;;
;; $NAMES without a local are addresses the code generator chose:
;;   $OUT/$CAP    output buffer and its size
;;   $IOV         24 scratch bytes for WASI calls: iovec, result, error text
;; Globals: $pos is how much of the output buffer is in use, $depth how
;; many calls are active (programs that recurse only).
;;
;; A number is an i64: the value as an integer at the decimal places the
;; code generator knows it has (a field's own).

;; ---- output ----

;; Write the buffered output to file descriptor $fd.
(func $flush (param $fd i32) (local $p i32) (local $n i32)
  (local.set $p (i32.const $OUT))
  (block $done
    (loop $more
      (br_if $done (i32.eqz (global.get $pos)))
      (i32.store (i32.const $IOV) (local.get $p))
      (i32.store offset=4 (i32.const $IOV) (global.get $pos))
      (br_if $done (call $fd_write (local.get $fd) (i32.const $IOV) (i32.const 1)
                                   (i32.add (i32.const $IOV) (i32.const 8))))
      (local.set $n (i32.load offset=8 (i32.const $IOV)))
      (local.set $p (i32.add (local.get $p) (local.get $n)))
      (global.set $pos (i32.sub (global.get $pos) (local.get $n)))
      (br $more)))
  (global.set $pos (i32.const 0)))

;; DISPLAY $l bytes at $p.
(func $out (param $p i32) (param $l i32) (local $n i32)
  (block $done
    (loop $more
      (br_if $done (i32.eqz (local.get $l)))
      (if (i32.eq (global.get $pos) (i32.const $CAP))
        (then (call $flush (i32.const 1))))
      (local.set $n (i32.sub (i32.const $CAP) (global.get $pos)))
      (if (i32.lt_u (local.get $l) (local.get $n))
        (then (local.set $n (local.get $l))))
      (memory.copy (i32.add (i32.const $OUT) (global.get $pos)) (local.get $p) (local.get $n))
      (global.set $pos (i32.add (global.get $pos) (local.get $n)))
      (local.set $p (i32.add (local.get $p) (local.get $n)))
      (local.set $l (i32.sub (local.get $l) (local.get $n)))
      (br $more))))

;; Write what is buffered and end the program.
(func $exit (param $code i32)
  (call $flush (i32.const 1))
  (call $proc_exit (local.get $code))
  (unreachable))

;; ---- run-time errors: "runtime error: <text> (line N)" on stderr, exit 1 ----

(func $err_begin
  (call $flush (i32.const 1))
  (call $out (i32.const $ERRTXT) (i32.const 15)))

(func $err_end (param $line i32)
  (if (local.get $line)
    (then
      (call $out (i32.const $LINETXT) (i32.const 7))
      (call $out_int (i64.extend_i32_u (local.get $line)))
      (call $out (i32.const $CLOSETXT) (i32.const 1))))
  (call $out (i32.const $NLTXT) (i32.const 1))
  (call $flush (i32.const 2))
  (call $proc_exit (i32.const 1))
  (unreachable))

(func $raise (param $p i32) (param $l i32) (param $line i32)
  (call $err_begin)
  (call $out (local.get $p) (local.get $l))
  (call $err_end (local.get $line)))

;; A message on stderr that doesn't end the program.
(func $warn (param $p i32) (param $l i32)
  (call $flush (i32.const 1))
  (call $out (local.get $p) (local.get $l))
  (call $flush (i32.const 2)))

(func $out_int (param $v i64) (local $p i32)
  (local.set $p (i32.const $NUM))
  (if (i64.lt_s (local.get $v) (i64.const 0))
    (then
      (i32.store8 (local.get $p) (i32.const '-'))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (local.set $v (i64.sub (i64.const 0) (local.get $v)))))
  (call $out (i32.const $NUM)
    (i32.sub (call $number (local.get $v) (i32.const 1) (local.get $p)) (i32.const $NUM))))

;; ---- calls ----

;; Count one more active call; $leave is inline.
(func $enter (param $line i32)
  (if (i32.ge_u (global.get $depth) (i32.const 8192))
    (then (call $raise (i32.const $DEEPTXT) (i32.const 19) (local.get $line))))
  (global.set $depth (i32.add (global.get $depth) (i32.const 1))))

;; ---- tables and reference modification ----

;; Check subscript $i against 1..$n; returns it counted from 0.
(func $sub (param $i i64) (param $n i64) (param $line i32) (result i32)
  (if (i32.or (i64.lt_s (local.get $i) (i64.const 1)) (i64.gt_s (local.get $i) (local.get $n)))
    (then
      (call $err_begin)
      (call $out (i32.const $SUBTXT) (i32.const 10))
      (call $out_int (local.get $i))
      (call $out (i32.const $RANGETXT) (i32.const 17))
      (call $out_int (local.get $n))
      (call $err_end (local.get $line))))
  (i32.sub (i32.wrap_i64 (local.get $i)) (i32.const 1)))

;; The address of ($s:$l) within the $size bytes at $base, checked.
(func $ref (param $base i32) (param $s i64) (param $l i64) (param $size i32)
           (param $name i32) (param $nlen i32) (param $line i32) (result i32)
  (if (i32.or (i32.or (i64.lt_s (local.get $s) (i64.const 1)) (i64.lt_s (local.get $l) (i64.const 1)))
              (i64.gt_s (i64.sub (i64.add (local.get $s) (local.get $l)) (i64.const 1))
                        (i64.extend_i32_u (local.get $size))))
    (then
      (call $err_begin)
      (call $out (i32.const $REFTXT) (i32.const 24))
      (call $out_int (local.get $s))
      (call $out (i32.const $COLONTXT) (i32.const 1))
      (call $out_int (local.get $l))
      (call $out (i32.const $REFOFTXT) (i32.const 18))
      (call $out (local.get $name) (local.get $nlen))
      (call $out (i32.const $OPENTXT) (i32.const 2))
      (call $out_int (i64.extend_i32_u (local.get $size)))
      (call $out (i32.const $BYTESTXT) (i32.const 7))
      (call $err_end (local.get $line))))
  (i32.sub (i32.add (local.get $base) (i32.wrap_i64 (local.get $s))) (i32.const 1)))

;; ---- numbers ----

;; The low $w decimal digits of $v (not negative), ending before $end.
(func $digits (param $v i64) (param $end i32) (param $w i32) (local $n i32)
  (block $done
    (block $small
      (loop $big
        (br_if $done (i32.eqz (local.get $w)))
        (br_if $small (i64.lt_u (local.get $v) (i64.const 4294967296)))
        (local.set $end (i32.sub (local.get $end) (i32.const 1)))
        (local.set $w (i32.sub (local.get $w) (i32.const 1)))
        (i32.store8 (local.get $end)
          (i32.add (i32.const '0') (i32.wrap_i64 (i64.rem_u (local.get $v) (i64.const 10)))))
        (local.set $v (i64.div_u (local.get $v) (i64.const 10)))
        (br $big)))
    (local.set $n (i32.wrap_i64 (local.get $v)))
    (loop $more
      (br_if $done (i32.eqz (local.get $w)))
      (local.set $end (i32.sub (local.get $end) (i32.const 1)))
      (local.set $w (i32.sub (local.get $w) (i32.const 1)))
      (i32.store8 (local.get $end)
        (i32.add (i32.const '0') (i32.rem_u (local.get $n) (i32.const 10))))
      (local.set $n (i32.div_u (local.get $n) (i32.const 10)))
      (br $more))))

;; Write $v (not negative) at $p, zero-padded to at least $w digits;
;; returns the address after it.
(func $number (param $v i64) (param $w i32) (param $p i32) (result i32) (local $t i64) (local $n i32)
  (local.set $t (local.get $v))
  (local.set $n (i32.const 1))
  (block $done
    (loop $more
      (br_if $done (i64.lt_u (local.get $t) (i64.const 10)))
      (local.set $t (i64.div_u (local.get $t) (i64.const 10)))
      (local.set $n (i32.add (local.get $n) (i32.const 1)))
      (br $more)))
  (if (i32.lt_s (local.get $n) (local.get $w))
    (then (local.set $n (local.get $w))))
  (local.set $p (i32.add (local.get $p) (local.get $n)))
  (call $digits (local.get $v) (local.get $p) (local.get $n))
  (local.get $p))

;; 10 to the power $k (0..18).
(func $pow10 (param $k i32) (result i64) (local $r i64)
  (local.set $r (i64.const 1))
  (block $done
    (loop $more
      (br_if $done (i32.lt_s (local.get $k) (i32.const 1)))
      (local.set $r (i64.mul (local.get $r) (i64.const 10)))
      (local.set $k (i32.sub (local.get $k) (i32.const 1)))
      (br $more)))
  (local.get $r))

;; Format $v, a number at $dec decimal places, at $dst as DISPLAY shows a
;; field of $int digits and $dec decimal places; $plus puts a + before a
;; value that isn't negative. Returns the length.
(func $format (param $v i64) (param $int i32) (param $dec i32) (param $plus i32) (param $dst i32)
              (result i32) (local $p i32) (local $f i64) (local $u i64)
  (local.set $p (local.get $dst))
  (if (i64.lt_s (local.get $v) (i64.const 0))
    (then
      (i32.store8 (local.get $p) (i32.const '-'))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (local.set $v (i64.sub (i64.const 0) (local.get $v))))
    (else
      (if (local.get $plus)
        (then
          (i32.store8 (local.get $p) (i32.const '+'))
          (local.set $p (i32.add (local.get $p) (i32.const 1)))))))
  (if (i32.lt_s (i32.const 18) (local.get $dec)) (then (local.set $dec (i32.const 18))))
  (local.set $u (call $pow10 (local.get $dec)))
  (local.set $p (call $number (i64.div_u (local.get $v) (local.get $u)) (local.get $int) (local.get $p)))
  (if (local.get $dec)
    (then
      (i32.store8 (local.get $p) (i32.const '.'))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (memory.fill (local.get $p) (i32.const '0') (local.get $dec))
      (local.set $f (i64.rem_u (local.get $v) (local.get $u)))
      (call $digits (local.get $f) (i32.add (local.get $p) (local.get $dec)) (local.get $dec))
      (local.set $p (i32.add (local.get $p) (local.get $dec)))))
  (i32.sub (local.get $p) (local.get $dst)))

;; DISPLAY a number.
(func $show (param $v i64) (param $int i32) (param $dec i32) (param $plus i32)
  (call $out (i32.const $NUM)
    (call $format (local.get $v) (local.get $int) (local.get $dec) (local.get $plus) (i32.const $NUM))))

;; Decode $n zoned decimal bytes. Anything but digits, with a negative sign
;; overpunched on the last ('{' or A-I), makes the whole field 0.
(func $zoned_get (param $p i32) (param $n i32) (result i64) (local $c i32) (local $d i64)
  (block $bad
    (br_if $bad (i32.eqz (local.get $n)))
    (loop $more
      (local.set $n (i32.sub (local.get $n) (i32.const 1)))
      (local.set $c (i32.sub (i32.load8_u (local.get $p)) (i32.const '0')))
      (if (i32.gt_u (local.get $c) (i32.const 9))
        (then
          (br_if $bad (local.get $n))
          ;; '{' is 75 above '0', 'A' is 17 above it
          (if (i32.eq (local.get $c) (i32.const 75))
            (then (local.set $c (i32.const 0)))
            (else
              (local.set $c (i32.sub (local.get $c) (i32.const 16)))
              (br_if $bad (i32.gt_u (i32.sub (local.get $c) (i32.const 1)) (i32.const 8)))))
          (return (i64.sub (i64.const 0)
            (i64.add (i64.mul (local.get $d) (i64.const 10)) (i64.extend_i32_u (local.get $c)))))))
      (local.set $d (i64.add (i64.mul (local.get $d) (i64.const 10)) (i64.extend_i32_u (local.get $c))))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (br_if $more (local.get $n)))
    (return (local.get $d)))
  (i64.const 0))

;; Encode $v as $n zoned decimal bytes.
(func $zoned_put (param $v i64) (param $p i32) (param $n i32) (local $c i32)
  (if (i64.ge_s (local.get $v) (i64.const 0))
    (then
      (call $digits (local.get $v) (i32.add (local.get $p) (local.get $n)) (local.get $n))
      (return)))
  (call $digits (i64.sub (i64.const 0) (local.get $v)) (i32.add (local.get $p) (local.get $n)) (local.get $n))
  (local.set $p (i32.sub (i32.add (local.get $p) (local.get $n)) (i32.const 1)))
  (local.set $c (i32.load8_u (local.get $p)))
  (i32.store8 (local.get $p)
    (select (i32.const '{') (i32.add (local.get $c) (i32.const 16)) (i32.eq (local.get $c) (i32.const '0')))))

;; Decode $n packed decimal (COMP-3) bytes.
(func $packed_get (param $p i32) (param $n i32) (result i64) (local $c i32) (local $d i64)
  (loop $more
    (local.set $c (i32.load8_u (local.get $p)))
    (local.set $d (i64.add (i64.mul (local.get $d) (i64.const 10))
                           (i64.extend_i32_u (i32.shr_u (local.get $c) (i32.const 4)))))
    (local.set $c (i32.and (local.get $c) (i32.const 15)))
    (local.set $p (i32.add (local.get $p) (i32.const 1)))
    (local.set $n (i32.sub (local.get $n) (i32.const 1)))
    (if (local.get $n)
      (then
        (local.set $d (i64.add (i64.mul (local.get $d) (i64.const 10)) (i64.extend_i32_u (local.get $c))))
        (br $more))))
  (if (i32.eq (local.get $c) (i32.const 13))
    (then (return (i64.sub (i64.const 0) (local.get $d)))))
  (local.get $d))

;; Encode $v as $n packed decimal bytes.
(func $packed_put (param $v i64) (param $p i32) (param $n i32) (local $b i32)
  (local.set $b (i32.const 12))
  (if (i64.lt_s (local.get $v) (i64.const 0))
    (then
      (local.set $b (i32.const 13))
      (local.set $v (i64.sub (i64.const 0) (local.get $v)))))
  (local.set $p (i32.add (local.get $p) (local.get $n)))
  (loop $more
    (local.set $p (i32.sub (local.get $p) (i32.const 1)))
    (i32.store8 (local.get $p)
      (i32.or (local.get $b)
        (i32.shl (i32.wrap_i64 (i64.rem_u (local.get $v) (i64.const 10))) (i32.const 4))))
    (local.set $v (i64.div_u (local.get $v) (i64.const 10)))
    (local.set $b (i32.wrap_i64 (i64.rem_u (local.get $v) (i64.const 10))))
    (local.set $v (i64.div_u (local.get $v) (i64.const 10)))
    (local.set $n (i32.sub (local.get $n) (i32.const 1)))
    (br_if $more (local.get $n))))

;; Load and store $n-byte big-endian words (BINARY, COMP), sign-extended.
(func $big_get (param $p i32) (param $n i32) (result i64) (local $d i64)
  (local.set $d (i64.load8_s (local.get $p)))
  (block $done
    (loop $more
      (local.set $n (i32.sub (local.get $n) (i32.const 1)))
      (br_if $done (i32.eqz (local.get $n)))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (local.set $d (i64.or (i64.shl (local.get $d) (i64.const 8)) (i64.load8_u (local.get $p))))
      (br $more)))
  (local.get $d))

(func $big_put (param $v i64) (param $p i32) (param $n i32)
  (loop $more
    (local.set $n (i32.sub (local.get $n) (i32.const 1)))
    (i64.store8 (i32.add (local.get $p) (local.get $n)) (local.get $v))
    (local.set $v (i64.shr_u (local.get $v) (i64.const 8)))
    (br_if $more (local.get $n))))

;; Round $v to a multiple of $m, half away from zero.
(func $round (param $v i64) (param $m i64) (result i64) (local $h i64)
  (local.set $h (i64.div_u (local.get $m) (i64.const 2)))
  (if (i64.lt_s (local.get $v) (i64.const 0))
    (then (local.set $h (i64.sub (i64.const 0) (local.get $h)))))
  (i64.mul (i64.div_s (i64.add (local.get $v) (local.get $h)) (local.get $m)) (local.get $m)))

(func $max (param $a i64) (param $b i64) (result i64)
  (select (local.get $a) (local.get $b) (i64.gt_s (local.get $a) (local.get $b))))

(func $min (param $a i64) (param $b i64) (result i64)
  (select (local.get $a) (local.get $b) (i64.lt_s (local.get $a) (local.get $b))))

;; The number written in $l bytes of text at $p, at $dec decimal places:
;; [spaces][sign]digits[.digits][spaces][sign][spaces]. An integer or
;; decimal part that isn't all digits counts as 0.
(func $parse (param $p i32) (param $l i32) (param $dec i32) (result i64)
             (local $c i32) (local $neg i32) (local $i i64) (local $f i64) (local $end i32) (local $k i32)
             (local $n i32) (local $bad i32)
  (local.set $end (i32.add (local.get $p) (local.get $l)))
  (block $ltrim
    (loop $more
      (br_if $ltrim (i32.ge_u (local.get $p) (local.get $end)))
      (br_if $ltrim (i32.eqz (call $blank (i32.load8_u (local.get $p)))))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (br $more)))
  (block $rtrim
    (loop $more
      (br_if $rtrim (i32.ge_u (local.get $p) (local.get $end)))
      (br_if $rtrim (i32.eqz (call $blank (i32.load8_u (i32.sub (local.get $end) (i32.const 1))))))
      (local.set $end (i32.sub (local.get $end) (i32.const 1)))
      (br $more)))
  ;; a trailing sign, and the spaces before it
  (if (i32.lt_u (local.get $p) (local.get $end))
    (then
      (local.set $c (i32.load8_u (i32.sub (local.get $end) (i32.const 1))))
      (if (i32.or (i32.eq (local.get $c) (i32.const '-')) (i32.eq (local.get $c) (i32.const '+')))
        (then
          (local.set $neg (i32.eq (local.get $c) (i32.const '-')))
          (local.set $end (i32.sub (local.get $end) (i32.const 1)))
          (block $rtrim2
            (loop $more
              (br_if $rtrim2 (i32.ge_u (local.get $p) (local.get $end)))
              (br_if $rtrim2 (i32.eqz (call $blank (i32.load8_u (i32.sub (local.get $end) (i32.const 1))))))
              (local.set $end (i32.sub (local.get $end) (i32.const 1)))
              (br $more)))))))
  (if (i32.lt_u (local.get $p) (local.get $end))
    (then
      (local.set $c (i32.load8_u (local.get $p)))
      (local.set $neg (i32.or (local.get $neg) (i32.eq (local.get $c) (i32.const '-'))))
      (local.set $p (i32.add (local.get $p) (i32.or (i32.eq (local.get $c) (i32.const '-'))
                                                     (i32.eq (local.get $c) (i32.const '+')))))))
  (block $int_done
    (loop $more
      (br_if $int_done (i32.ge_u (local.get $p) (local.get $end)))
      (local.set $c (i32.sub (i32.load8_u (local.get $p)) (i32.const '0')))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (br_if $int_done (i32.eq (local.get $c) (i32.const -2)))   ;; '.'
      (if (i32.gt_u (local.get $c) (i32.const 9))
        (then (local.set $k (i32.const 1)))
        (else
          (local.set $i (i64.add (i64.mul (local.get $i) (i64.const 10)) (i64.extend_i32_u (local.get $c))))))
      (br $more)))
  (if (local.get $k) (then (local.set $i (i64.const 0))))
  ;; the first $dec digits of the decimal part, padded with zeros
  (block $frac_done
    (loop $more
      (br_if $frac_done (i32.ge_u (local.get $p) (local.get $end)))
      (local.set $c (i32.sub (i32.load8_u (local.get $p)) (i32.const '0')))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (if (i32.gt_u (local.get $c) (i32.const 9))
        (then (local.set $bad (i32.const 1)))
        (else
          (if (i32.lt_s (local.get $n) (local.get $dec))
            (then
              (local.set $f (i64.add (i64.mul (local.get $f) (i64.const 10)) (i64.extend_i32_u (local.get $c))))
              (local.set $n (i32.add (local.get $n) (i32.const 1)))))))
      (br $more)))
  (if (local.get $bad) (then (local.set $f (i64.const 0)) (local.set $n (local.get $dec))))
  (block $pad_done
    (loop $more
      (br_if $pad_done (i32.eqz (i32.lt_s (local.get $n) (local.get $dec))))
      (local.set $f (i64.mul (local.get $f) (i64.const 10)))
      (local.set $n (i32.add (local.get $n) (i32.const 1)))
      (br $more)))
  (local.set $i (i64.add (i64.mul (local.get $i) (call $pow10 (local.get $dec))) (local.get $f)))
  (if (local.get $neg) (then (return (i64.sub (i64.const 0) (local.get $i)))))
  (local.get $i))

(func $blank (param $c i32) (result i32)
  (i32.or (i32.eq (local.get $c) (i32.const 32))
          (i32.le_u (i32.sub (local.get $c) (i32.const 9)) (i32.const 4))))

;; ---- text ----

;; Store $l bytes of text at $p into the $cap bytes at $dst, cut or padded
;; with spaces.
(func $put (param $p i32) (param $l i32) (param $dst i32) (param $cap i32)
  (if (i32.gt_u (local.get $l) (local.get $cap))
    (then (local.set $l (local.get $cap))))
  (memory.copy (local.get $dst) (local.get $p) (local.get $l))
  (memory.fill (i32.add (local.get $dst) (local.get $l)) (i32.const 32)
               (i32.sub (local.get $cap) (local.get $l))))

;; The length of the $l bytes at $p without their trailing spaces.
(func $rtrim (param $p i32) (param $l i32) (result i32)
  (block $done
    (loop $more
      (br_if $done (i32.eqz (local.get $l)))
      (br_if $done (i32.ne (i32.load8_u (i32.sub (i32.add (local.get $p) (local.get $l)) (i32.const 1)))
                           (i32.const 32)))
      (local.set $l (i32.sub (local.get $l) (i32.const 1)))
      (br $more)))
  (local.get $l))

;; Move the $n bytes at $p left over their leading spaces, padded with
;; spaces on the right.
(func $ljust (param $p i32) (param $n i32) (local $k i32)
  (block $done
    (loop $more
      (br_if $done (i32.eq (local.get $k) (local.get $n)))
      (br_if $done (i32.ne (i32.load8_u (i32.add (local.get $p) (local.get $k))) (i32.const 32)))
      (local.set $k (i32.add (local.get $k) (i32.const 1)))
      (br $more)))
  (call $put (i32.add (local.get $p) (local.get $k)) (i32.sub (local.get $n) (local.get $k))
             (local.get $p) (local.get $n)))

;; Change the case of the letters $from to $from + 25 in the $n bytes at $p.
(func $recase (param $p i32) (param $n i32) (param $from i32) (local $c i32)
  (block $done
    (loop $more
      (br_if $done (i32.eqz (local.get $n)))
      (local.set $c (i32.load8_u (local.get $p)))
      (if (i32.lt_u (i32.sub (local.get $c) (local.get $from)) (i32.const 26))
        (then (i32.store8 (local.get $p) (i32.xor (local.get $c) (i32.const 32)))))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (local.set $n (i32.sub (local.get $n) (i32.const 1)))
      (br $more))))

;; Compare two texts, the shorter one padded with spaces: <0, 0 or >0.
(func $compare (param $p i32) (param $l i32) (param $q i32) (param $m i32) (result i32)
               (local $a i32) (local $b i32)
  (loop $more
    (if (i32.eqz (i32.or (local.get $l) (local.get $m)))
      (then (return (i32.const 0))))
    (local.set $a (i32.const 32))
    (local.set $b (i32.const 32))
    (if (local.get $l)
      (then
        (local.set $a (i32.load8_u (local.get $p)))
        (local.set $p (i32.add (local.get $p) (i32.const 1)))
        (local.set $l (i32.sub (local.get $l) (i32.const 1)))))
    (if (local.get $m)
      (then
        (local.set $b (i32.load8_u (local.get $q)))
        (local.set $q (i32.add (local.get $q) (i32.const 1)))
        (local.set $m (i32.sub (local.get $m) (i32.const 1)))))
    (br_if $more (i32.eq (local.get $a) (local.get $b))))
  (i32.sub (local.get $a) (local.get $b)))

;; $compare by the weights of a PROGRAM COLLATING SEQUENCE, at $COLL.
(func $compare_w (param $p i32) (param $l i32) (param $q i32) (param $m i32) (result i32)
               (local $a i32) (local $b i32)
  (loop $more
    (if (i32.eqz (i32.or (local.get $l) (local.get $m)))
      (then (return (i32.const 0))))
    (local.set $a (i32.const 32))
    (local.set $b (i32.const 32))
    (if (local.get $l)
      (then
        (local.set $a (i32.load8_u (local.get $p)))
        (local.set $p (i32.add (local.get $p) (i32.const 1)))
        (local.set $l (i32.sub (local.get $l) (i32.const 1)))))
    (if (local.get $m)
      (then
        (local.set $b (i32.load8_u (local.get $q)))
        (local.set $q (i32.add (local.get $q) (i32.const 1)))
        (local.set $m (i32.sub (local.get $m) (i32.const 1)))))
    (br_if $more (i32.eq (local.get $a) (local.get $b))))
  (i32.sub (i32.load8_u (i32.add (i32.const $COLL) (local.get $a)))
           (i32.load8_u (i32.add (i32.const $COLL) (local.get $b)))))

;; How many bytes at $p (of $l) are repeats of the $m bytes at $q.
(func $skip_all (param $p i32) (param $l i32) (param $q i32) (param $m i32) (result i32)
             (local $k i32)
  (block $done
    (loop $more
      (br_if $done (i32.lt_u (i32.sub (local.get $l) (local.get $k)) (local.get $m)))
      (br_if $done (i32.eqz (call $same (i32.add (local.get $p) (local.get $k)) (local.get $q) (local.get $m))))
      (local.set $k (i32.add (local.get $k) (local.get $m)))
      (br $more)))
  (local.get $k))

;; Are the $n bytes at $p and $q the same?
(func $same (param $p i32) (param $q i32) (param $n i32) (result i32)
  (loop $more
    (if (i32.eqz (local.get $n)) (then (return (i32.const 1))))
    (local.set $n (i32.sub (local.get $n) (i32.const 1)))
    (br_if $more (i32.eq (i32.load8_u (i32.add (local.get $p) (local.get $n)))
                         (i32.load8_u (i32.add (local.get $q) (local.get $n))))))
  (i32.const 0))

;; How many of the $l bytes at $p come before the first ($q, $m); all of
;; them if it isn't there or is empty.
(func $upto (param $p i32) (param $l i32) (param $q i32) (param $m i32) (result i32) (local $i i32)
  (if (local.get $m)
    (then
      (block $done
        (loop $more
          (br_if $done (i32.gt_u (i32.add (local.get $i) (local.get $m)) (local.get $l)))
          (if (call $same (i32.add (local.get $p) (local.get $i)) (local.get $q) (local.get $m))
            (then (return (local.get $i))))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br $more)))))
  (local.get $l))

;; $a - $b, or 0 if that is negative.
(func $less (param $a i32) (param $b i32) (result i32)
  (select (i32.sub (local.get $a) (local.get $b)) (i32.const 0) (i32.gt_u (local.get $a) (local.get $b))))

;; Append ($p, $l) at offset $w of the $cap bytes at $dst; returns the new
;; offset.
(func $append (param $w i32) (param $p i32) (param $l i32) (param $dst i32) (param $cap i32) (result i32)
  (if (i32.gt_u (local.get $l) (i32.sub (local.get $cap) (local.get $w)))
    (then (local.set $l (i32.sub (local.get $cap) (local.get $w)))))
  (memory.copy (i32.add (local.get $dst) (local.get $w)) (local.get $p) (local.get $l))
  (i32.add (local.get $w) (local.get $l)))

;; INSPECT TALLYING: how often ($q, $m) is in the $n bytes at $p.
;; $mode: 0 ALL, 1 LEADING, 2 TRAILING.
(func $tally (param $p i32) (param $n i32) (param $q i32) (param $m i32) (param $mode i32) (result i32)
             (local $c i32)
  (block $done
    (br_if $done (i32.eqz (local.get $m)))
    (loop $more
      (br_if $done (i32.lt_u (local.get $n) (local.get $m)))
      (if (call $same
            (select (i32.sub (i32.add (local.get $p) (local.get $n)) (local.get $m)) (local.get $p)
                    (i32.eq (local.get $mode) (i32.const 2)))
            (local.get $q) (local.get $m))
        (then
          (local.set $c (i32.add (local.get $c) (i32.const 1)))
          (local.set $n (i32.sub (local.get $n) (local.get $m)))
          (if (i32.ne (local.get $mode) (i32.const 2))
            (then (local.set $p (i32.add (local.get $p) (local.get $m))))))
        (else
          (br_if $done (local.get $mode))
          (local.set $p (i32.add (local.get $p) (i32.const 1)))
          (local.set $n (i32.sub (local.get $n) (i32.const 1)))))
      (br $more)))
  (local.get $c))

;; INSPECT REPLACING: the $n bytes at $p with ($q, $m) replaced by ($r, $k),
;; built in the $cap bytes at $dst. Returns the length built.
(func $replace (param $p i32) (param $n i32) (param $q i32) (param $m i32) (param $r i32) (param $k i32)
               (param $mode i32) (param $dst i32) (param $cap i32) (result i32)
               (local $w i32) (local $c i32)
  (if (i32.eq (local.get $mode) (i32.const 2))
    (then
      (local.set $c (call $tally (local.get $p) (local.get $n) (local.get $q) (local.get $m) (i32.const 2)))
      (local.set $w (call $append (i32.const 0) (local.get $p)
        (i32.sub (local.get $n) (i32.mul (local.get $c) (local.get $m))) (local.get $dst) (local.get $cap)))
      (loop $tail
        (if (local.get $c)
          (then
            (local.set $c (i32.sub (local.get $c) (i32.const 1)))
            (local.set $w (call $append (local.get $w) (local.get $r) (local.get $k) (local.get $dst) (local.get $cap)))
            (br $tail))))
      (return (local.get $w))))
  (block $done
    (loop $more
      (br_if $done (i32.eqz (local.get $n)))
      (local.set $c (i32.const 0))
      (if (i32.ge_u (local.get $n) (local.get $m))
        (then (local.set $c (call $same (local.get $p) (local.get $q) (local.get $m)))))
      (if (local.get $c)
        (then
          (local.set $w (call $append (local.get $w) (local.get $r) (local.get $k) (local.get $dst) (local.get $cap)))
          (local.set $c (local.get $m)))
        (else
          ;; LEADING stops at the first byte that doesn't match
          (local.set $c (select (local.get $n) (i32.const 1) (local.get $mode)))
          (local.set $w (call $append (local.get $w) (local.get $p) (local.get $c) (local.get $dst) (local.get $cap)))))
      (local.set $p (i32.add (local.get $p) (local.get $c)))
      (local.set $n (i32.sub (local.get $n) (local.get $c)))
      (br $more)))
  (local.get $w))

;; ---- files: $slot is where the program keeps the descriptor (0: closed) ----

;; Open a file of the first preopened directory; returns 1 if it opened.
;; $mode: 0 input, 1 output, 2 extend (append, create if missing)
(func $open (param $name i32) (param $l i32) (param $mode i32) (param $slot i32) (result i32)
  (if (call $path_open (i32.const 3) (i32.const 1) (local.get $name) (local.get $l)
        (select (i32.const 1)                                         ;; extend: create
          (select (i32.const 9) (i32.const 0) (local.get $mode))      ;; create, truncate
          (i32.eq (local.get $mode) (i32.const 2)))
        (select (i64.const 64) (i64.const 2) (local.get $mode))      ;; the right to write, to read
        (i64.const 0)
        (i32.eq (local.get $mode) (i32.const 2))                      ;; extend: append
        (i32.add (i32.const $IOV) (i32.const 8)))
    (then (return (i32.const 0))))
  (call $close (local.get $slot))
  (i32.store (local.get $slot) (i32.load offset=8 (i32.const $IOV)))
  (i32.const 1))

(func $close (param $slot i32)
  (if (i32.load (local.get $slot))
    (then
      (drop (call $fd_close (i32.load (local.get $slot))))
      (i32.store (local.get $slot) (i32.const 0)))))

;; Write a record; returns the FILE STATUS as an index into $STATTXT.
(func $write (param $slot i32) (param $p i32) (param $l i32) (result i32)
  (if (i32.eqz (i32.load (local.get $slot)))
    (then (return (i32.const 2))))
  (i32.store (i32.const $IOV) (local.get $p))
  (i32.store offset=4 (i32.const $IOV) (local.get $l))
  (select (i32.const 3) (i32.const 0)
    (call $fd_write (i32.load (local.get $slot)) (i32.const $IOV) (i32.const 1)
                    (i32.add (i32.const $IOV) (i32.const 8)))))

;; Write a LINE SEQUENTIAL record: its $l bytes at $p without the trailing
;; spaces, then a line feed. Returns the FILE STATUS as $write does.
(func $write_line (param $slot i32) (param $p i32) (param $l i32) (result i32)
  (if (i32.eqz (i32.load (local.get $slot)))
    (then (return (i32.const 2))))
  (i32.store8 offset=20 (i32.const $IOV) (i32.const 10))
  (i32.store (i32.const $IOV) (local.get $p))
  (i32.store offset=4 (i32.const $IOV) (call $rtrim (local.get $p) (local.get $l)))
  (i32.store offset=8 (i32.const $IOV) (i32.add (i32.const $IOV) (i32.const 20)))
  (i32.store offset=12 (i32.const $IOV) (i32.const 1))
  (select (i32.const 3) (i32.const 0)
    (call $fd_write (i32.load (local.get $slot)) (i32.const $IOV) (i32.const 2)
                    (i32.add (i32.const $IOV) (i32.const 16)))))

;; Read the next line of a LINE SEQUENTIAL file to the $l bytes at $dst,
;; cut or space-padded, without its line feed (or a carriage return before
;; it); returns the FILE STATUS as $read does.
(func $read_line (param $slot i32) (param $dst i32) (param $l i32) (result i32)
             (local $k i32) (local $tot i32) (local $b i32)
  (if (i32.eqz (i32.load (local.get $slot)))
    (then (return (i32.const 2))))
  (memory.fill (local.get $dst) (i32.const 32) (local.get $l))
  (block $done
    (loop $more
      (i32.store (i32.const $IOV) (i32.add (i32.const $IOV) (i32.const 20)))
      (i32.store offset=4 (i32.const $IOV) (i32.const 1))
      (if (call $fd_read (i32.load (local.get $slot)) (i32.const $IOV) (i32.const 1)
                         (i32.add (i32.const $IOV) (i32.const 8)))
        (then (return (i32.const 3))))
      (if (i32.eqz (i32.load offset=8 (i32.const $IOV)))
        (then
          (br_if $done (local.get $tot))
          (return (i32.const 1))))
      (local.set $b (i32.load8_u offset=20 (i32.const $IOV)))
      (br_if $done (i32.eq (local.get $b) (i32.const 10)))
      (local.set $tot (i32.add (local.get $tot) (i32.const 1)))
      (if (i32.lt_u (local.get $k) (local.get $l))
        (then
          (i32.store8 (i32.add (local.get $dst) (local.get $k)) (local.get $b))
          (local.set $k (i32.add (local.get $k) (i32.const 1)))))
      (br $more)))
  (if (local.get $k)
    (then
      (if (i32.eq (i32.load8_u (i32.sub (i32.add (local.get $dst) (local.get $k)) (i32.const 1)))
                  (i32.const 13))
        (then (i32.store8 (i32.sub (i32.add (local.get $dst) (local.get $k)) (i32.const 1))
                          (i32.const 32))))))
  (i32.const 0))

;; Write a RECORD VARYING record: its length $n (cut to 0..$l) as 2
;; big-endian bytes and 2 zero bytes, then that many bytes at $p.
(func $write_var (param $slot i32) (param $p i32) (param $l i32) (param $n i64) (result i32)
             (local $k i32)
  (if (i32.eqz (i32.load (local.get $slot)))
    (then (return (i32.const 2))))
  (local.set $k (i32.wrap_i64 (local.get $n)))
  (if (i64.lt_s (local.get $n) (i64.const 0)) (then (local.set $k (i32.const 0))))
  (if (i64.lt_s (i64.extend_i32_u (local.get $l)) (local.get $n)) (then (local.set $k (local.get $l))))
  (i32.store8 offset=20 (i32.const $IOV) (i32.shr_u (local.get $k) (i32.const 8)))
  (i32.store8 offset=21 (i32.const $IOV) (local.get $k))
  (i32.store8 offset=22 (i32.const $IOV) (i32.const 0))
  (i32.store8 offset=23 (i32.const $IOV) (i32.const 0))
  (i32.store (i32.const $IOV) (i32.add (i32.const $IOV) (i32.const 20)))
  (i32.store offset=4 (i32.const $IOV) (i32.const 4))
  (i32.store offset=8 (i32.const $IOV) (local.get $p))
  (i32.store offset=12 (i32.const $IOV) (local.get $k))
  (select (i32.const 3) (i32.const 0)
    (call $fd_write (i32.load (local.get $slot)) (i32.const $IOV) (i32.const 2)
                    (i32.add (i32.const $IOV) (i32.const 16)))))

;; Read the next RECORD VARYING record to the $l bytes at $dst, cut or
;; space-padded, its length left at $IOV+16; returns the FILE STATUS as
;; $read does.
(func $read_var (param $slot i32) (param $dst i32) (param $l i32) (result i32)
             (local $n i32) (local $m i32)
  (if (i32.eqz (i32.load (local.get $slot)))
    (then (return (i32.const 2))))
  (memory.fill (local.get $dst) (i32.const 32) (local.get $l))
  (i32.store (i32.const $IOV) (i32.add (i32.const $IOV) (i32.const 20)))
  (i32.store offset=4 (i32.const $IOV) (i32.const 4))
  (if (call $fd_read (i32.load (local.get $slot)) (i32.const $IOV) (i32.const 1)
                     (i32.add (i32.const $IOV) (i32.const 8)))
    (then (return (i32.const 3))))
  (if (i32.eqz (i32.load offset=8 (i32.const $IOV)))
    (then (return (i32.const 1))))
  (local.set $n (i32.or (i32.shl (i32.load8_u offset=20 (i32.const $IOV)) (i32.const 8))
                        (i32.load8_u offset=21 (i32.const $IOV))))
  (local.set $m (local.get $n))
  (if (i32.lt_u (local.get $l) (local.get $n)) (then (local.set $m (local.get $l))))
  (i32.store (i32.const $IOV) (local.get $dst))
  (i32.store offset=4 (i32.const $IOV) (local.get $m))
  (if (call $fd_read (i32.load (local.get $slot)) (i32.const $IOV) (i32.const 1)
                     (i32.add (i32.const $IOV) (i32.const 8)))
    (then (return (i32.const 3))))
  ;; what a record holds past the item is skipped
  (block $done
    (loop $more
      (br_if $done (i32.eqz (i32.lt_u (local.get $m) (local.get $n))))
      (i32.store (i32.const $IOV) (i32.add (i32.const $IOV) (i32.const 20)))
      (i32.store offset=4 (i32.const $IOV) (i32.const 1))
      (drop (call $fd_read (i32.load (local.get $slot)) (i32.const $IOV) (i32.const 1)
                           (i32.add (i32.const $IOV) (i32.const 8))))
      (local.set $m (i32.add (local.get $m) (i32.const 1)))
      (br $more)))
  (i32.store offset=16 (i32.const $IOV) (local.get $n))
  (i32.const 0))

;; Read a record of $l bytes to $dst, space-padded; returns the FILE STATUS
;; as an index into $STATTXT.
(func $read (param $slot i32) (param $dst i32) (param $l i32) (result i32)
  (if (i32.eqz (i32.load (local.get $slot)))
    (then (return (i32.const 2))))
  (memory.fill (local.get $dst) (i32.const 32) (local.get $l))
  (i32.store (i32.const $IOV) (local.get $dst))
  (i32.store offset=4 (i32.const $IOV) (local.get $l))
  (if (call $fd_read (i32.load (local.get $slot)) (i32.const $IOV) (i32.const 1)
                     (i32.add (i32.const $IOV) (i32.const 8)))
    (then (return (i32.const 3))))
  (i32.eqz (i32.load offset=8 (i32.const $IOV))))
