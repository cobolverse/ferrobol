      * Each field keeps its own decimal places, up to 18 digits
      * (issues #2, #3, #6 and #27's number items).
       IDENTIFICATION DIVISION.
       PROGRAM-ID. NUMBERS.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 A3       PIC 9(6)V999 VALUE 549398.711.
       01 B4       PIC S9(4)V9(4) VALUE -12.3456.
       01 P4       PIC S9(5)V9(4) COMP-3 VALUE 1.0625.
       01 W3       PIC S9(6)V999 COMP VALUE 2.125.
       01 BIG      PIC 9(18) VALUE 123456789012345678.
       01 SQ       PIC 9(9) VALUE 999999999.
       01 P18      PIC 9(18).
       01 Q2       PIC 9(3)V99.
       01 R2       PIC 9(3)V99.
       01 Q        PIC 9(9).
       01 R        PIC 9(9).
       01 A9       PIC 9(9) VALUE 7.
       01 T        PIC X(12).
       01 TXT      PIC X(10) VALUE "  3.14159".
       01 N4       PIC 9(3)V9(4).
       01 F18      PIC V9(18).
       01 C        PIC 9(2) VALUE 0.
       PROCEDURE DIVISION.
           DISPLAY "A3 " A3 " B4 " B4 " P4 " P4 " W3 " W3
           ADD 0.0005 TO A3
           DISPLAY "A3+.0005 " A3
           COMPUTE B4 = B4 * 2
           DISPLAY "B4*2 " B4
           COMPUTE P4 = P4 / 4
           DISPLAY "P4/4 " P4
           COMPUTE W3 ROUNDED = W3 / 3
           DISPLAY "W3/3 " W3
           DISPLAY "BIG " BIG
           COMPUTE P18 = SQ * SQ
           DISPLAY "SQ*SQ " P18
           COMPUTE P18 = P18 / 3
           DISPLAY "/3 " P18
           COMPUTE Q2 = 2.00 / 3 + 0.005
           COMPUTE R2 ROUNDED = 2.00 / 3
           DISPLAY "Q2 " Q2 " R2 " R2
           COMPUTE Q = A9 / 2
           COMPUTE R = A9 - Q * 2
           DISPLAY "Q " Q " R " R
           MOVE A3 TO T
           DISPLAY "T [" T "]"
           MOVE FUNCTION NUMVAL(TXT) TO N4
           DISPLAY "N4 " N4
           COMPUTE F18 = 1 / 3
           DISPLAY "F18 " F18
           MOVE 1234 TO C
           DISPLAY "C " C
           IF A3 > 549398.7109 AND A3 < 549398.7111
               DISPLAY "CMP ok"
           END-IF
           STOP RUN.
