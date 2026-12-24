       IDENTIFICATION DIVISION.
       PROGRAM-ID. REFMOD.
      * Reference modification: bytes of an item, read and written,
      * on plain and subscripted items, with expressions.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 LINE-TEXT              PIC X(20)
                                 VALUE "BREW /pot-3 HTTP/1.1".
       01 BUF                    PIC X(12) VALUE ALL "-".
       01 P                      PIC 99 VALUE 6.
       01 N                      PIC 99 VALUE 5.
       01 TAB.
          05 ENTRY-TXT           PIC X(6) OCCURS 3.
       01 I                      PIC 9.
       01 ONE-CHAR               PIC X.
       PROCEDURE DIVISION.
           DISPLAY LINE-TEXT(1:4) "|" LINE-TEXT(P:N) "|"
                   LINE-TEXT(P + 5:)
           MOVE LINE-TEXT(P:N) TO BUF
           DISPLAY "[" BUF "]"
           MOVE "abc" TO BUF(4:3)
           MOVE "XYZ" TO BUF(11:)
           DISPLAY "[" BUF "]"
           MOVE "1234567" TO BUF(2:2)
           DISPLAY "[" BUF "]"
           PERFORM VARYING I FROM 1 BY 1 UNTIL I > 3
               MOVE "......" TO ENTRY-TXT(I)
               MOVE I TO ENTRY-TXT(I)(I:1)
           END-PERFORM
           DISPLAY TAB
           MOVE ENTRY-TXT(2)(2:1) TO ONE-CHAR
           DISPLAY "[" ONE-CHAR "]"
           IF LINE-TEXT(P:1) = "/"
               DISPLAY "slash at " P
           END-IF
           IF LINE-TEXT(1:4) NOT = "POST"
               DISPLAY "not POST"
           END-IF
           EVALUATE LINE-TEXT(P + 5:1)
               WHEN "3" DISPLAY "pot 3"
               WHEN OTHER DISPLAY "other pot"
           END-EVALUATE
           STOP RUN.
